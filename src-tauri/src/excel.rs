//! Write only the caller's captured rows and subtotals. No connection to the
//! live collector or database is needed at export time.
use crate::{Counts, Snapshot};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, FixedOffset, Utc};
use rust_xlsxwriter::{Format, Workbook, Worksheet};
use std::path::Path;

const INDIVIDUAL: &str = "Individual Benches";
const SUMMARY: &str = "Jurisdiction Summary";
const METRICS: [&str; 4] = ["Filed", "Registered", "Disposed", "Pending"];

fn ist() -> FixedOffset {
    FixedOffset::east_opt(19_800).unwrap()
}

pub fn suggested_name(now: DateTime<Utc>) -> String {
    now.with_timezone(&ist())
        .format("GSTAT_%y%m%d_%H%M%S.xlsx")
        .to_string()
}

struct Style {
    heading: Format,
    number: Format,
    timestamp: Format,
}

impl Style {
    fn sheet<'a>(
        &self,
        book: &'a mut Workbook,
        name: &str,
        headers: &[(&str, f64)],
        n: usize,
    ) -> Result<&'a mut Worksheet> {
        let sheet = book.add_worksheet();
        sheet
            .set_name(name)?
            .set_tab_color(0xE68A28)
            .set_freeze_panes(1, 1)?;
        sheet.set_row_height(0, 23)?;
        for (col, (label, width)) in headers.iter().enumerate() {
            sheet.set_column_width(col as u16, *width)?;
            sheet.write_string_with_format(0, col as u16, *label, &self.heading)?;
        }
        if n > 0 {
            sheet.autofilter(0, 0, n as u32, headers.len() as u16 - 1)?;
        }
        Ok(sheet)
    }

    fn metrics(
        &self,
        sheet: &mut Worksheet,
        row: u32,
        col: u16,
        values: Option<Counts>,
    ) -> Result<()> {
        if let Some(values) = values {
            for (i, value) in values.iter().enumerate() {
                ensure!(
                    *value < 1_000_000_000_000_000,
                    "{} exceeds Excel's 15-digit precision",
                    METRICS[i]
                );
                sheet.write_number_with_format(row, col + i as u16, *value as f64, &self.number)?;
            }
        }
        Ok(())
    }

    fn time(&self, sheet: &mut Worksheet, row: u32, col: u16, time: Option<i64>) -> Result<()> {
        if let Some(ms) = time {
            let local = DateTime::from_timestamp_millis(ms)
                .context("Invalid collection time")?
                .with_timezone(&ist())
                .naive_local();
            sheet.write_datetime_with_format(row, col, local, &self.timestamp)?;
        }
        Ok(())
    }
}

fn status(values: Option<Counts>, stale: bool) -> &'static str {
    match (values, stale) {
        (None, _) => "Unavailable",
        (Some(_), true) => "Older reading",
        (Some(_), false) => "Verified",
    }
}

pub fn write(snapshot: &Snapshot, path: &Path) -> Result<()> {
    let mut book = Workbook::new();
    let style = Style {
        heading: Format::new()
            .set_bold()
            .set_background_color(0x3C302B)
            .set_font_color(0xFFDBA8),
        number: Format::new().set_num_format("#,##0"),
        timestamp: Format::new().set_num_format("dd mmm yyyy hh:mm:ss.000"),
    };
    let mut columns = vec![("Bench", 30.), ("Jurisdiction", 58.)];
    columns.extend(METRICS.map(|label| (label, 21.)));
    columns.extend([("Collected (IST)", 30.), ("Status", 19.)]);
    let sheet = style.sheet(&mut book, INDIVIDUAL, &columns, snapshot.rows.len())?;
    for (i, r) in snapshot.rows.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write_string(row, 0, &r.bench.name)?;
        sheet.write_string(
            row,
            1,
            if r.bench.jurisdiction.trim().is_empty() {
                "Unmapped"
            } else {
                &r.bench.jurisdiction
            },
        )?;
        style.metrics(sheet, row, 2, r.counts)?;
        style.time(sheet, row, 6, r.time)?;
        sheet.write_string(row, 7, status(r.counts, r.stale))?;
    }

    let mut columns = vec![("Jurisdiction", 58.)];
    columns.extend(METRICS.map(|label| (label, 21.)));
    columns.extend([
        ("Earliest (IST)", 30.),
        ("Latest (IST)", 30.),
        ("Status", 19.),
    ]);
    let sheet = style.sheet(&mut book, SUMMARY, &columns, snapshot.groups.len())?;
    sheet.set_footer(
        "&LCalculated sums of published bench counts. Cases may overlap across benches.",
    );
    for (i, g) in snapshot.groups.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write_string(row, 0, &g.name)?;
        style.metrics(sheet, row, 1, g.counts)?;
        style.time(sheet, row, 5, g.earliest)?;
        style.time(sheet, row, 6, g.latest)?;
        sheet.write_string(row, 7, status(g.counts, g.stale))?;
    }
    book.save(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{history::Store, Bench, Failure};
    use calamine::{open_workbook, Data, DataType, Reader, Xlsx};

    #[test]
    fn proposed_file_name_rolls_over_at_ist_midnight() {
        let utc = "2026-12-31T18:30:01Z".parse().unwrap();
        assert_eq!(suggested_name(utc), "GSTAT_270101_000001.xlsx");
    }

    #[test]
    fn export_follows_captured_revision_even_as_collection_continues() -> Result<()> {
        let mut store = Store::open(Path::new(":memory:"))?;
        let benches = [
            ("a", "=2+2", "North"),
            ("b", "B", "North"),
            ("c", "C", "South"),
        ]
        .map(|(id, name, region)| Bench {
            id: id.into(),
            name: name.into(),
            jurisdiction: region.into(),
            path: format!("/{id}"),
        });
        let t = 66_599_123; // 23:59:59.123 IST
        let run = store.start("manual", 1, t - 5000)?;
        store.record(run, &benches[0], t - 5000, Ok([0, 1, 2, 234]))?;
        store.record(run, &benches[0], t, Ok([0, 1, 2, 234]))?;
        store.record(run, &benches[1], t + 1000, Ok([12, 8, 3, 107]))?;
        store.record(
            run,
            &benches[1],
            t + 2000,
            Err(&Failure {
                code: "timeout".into(),
                message: "Timeout".into(),
                retry_after: None,
            }),
        )?;
        let snapshot = store.snapshot_at(&benches, t + 3000)?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("report.xlsx");
        std::thread::scope(|scope| -> Result<()> {
            let export = scope.spawn(|| write(&snapshot, &path));
            let run = store.start("hourly", 1, t + 4000)?;
            for bench in &benches {
                store.record(run, bench, t + 5000, Ok([999; 4]))?;
            }
            export.join().unwrap()
        })?;
        let mut book: Xlsx<_> = open_workbook(path)?;
        assert_eq!(book.sheet_names(), [INDIVIDUAL, SUMMARY]);
        for name in book.sheet_names() {
            assert_eq!(book.worksheet_formula(&name)?.used_cells().count(), 0);
        }
        let rows = book.worksheet_range(INDIVIDUAL)?;
        let groups = book.worksheet_range(SUMMARY)?;
        assert_eq!(rows.get_size(), (4, 8));
        assert_eq!(groups.get_size(), (3, 8));
        assert_eq!(
            rows.rows()
                .next()
                .unwrap()
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>(),
            [
                "Bench",
                "Jurisdiction",
                "Filed",
                "Registered",
                "Disposed",
                "Pending",
                "Collected (IST)",
                "Status"
            ]
        );
        assert_eq!(
            groups
                .rows()
                .next()
                .unwrap()
                .iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>(),
            [
                "Jurisdiction",
                "Filed",
                "Registered",
                "Disposed",
                "Pending",
                "Earliest (IST)",
                "Latest (IST)",
                "Status"
            ]
        );
        let text = |v: &str| Data::String(v.to_owned());
        for (i, (name, region, status)) in [
            ("=2+2", "North", "Verified"),
            ("B", "North", "Older reading"),
            ("C", "South", "Unavailable"),
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(rows[(i + 1, 0)], text(name));
            assert_eq!(rows[(i + 1, 1)], text(region));
            assert_eq!(rows[(i + 1, 7)], text(status));
        }
        for i in 0..4 {
            assert_eq!(rows[(1, i + 2)], Data::Float([0., 1., 2., 234.][i]));
            assert_eq!(rows[(2, i + 2)], Data::Float([12., 8., 3., 107.][i]));
            assert_eq!(groups[(1, i + 1)], Data::Float([12., 9., 5., 341.][i]));
        }
        for i in 2..=6 {
            assert_eq!(rows[(3, i)], Data::Empty);
        }
        for i in 1..=6 {
            assert_eq!(groups[(2, i)], Data::Empty);
        }
        assert_eq!(groups[(1, 0)], text("North"));
        assert_eq!(groups[(2, 0)], text("South"));
        assert_eq!(groups[(1, 7)], text("Older reading"));
        assert_eq!(groups[(2, 7)], text("Unavailable"));
        for (i, expected) in ["1970-01-01 23:59:59.123", "1970-01-02 00:00:00.123"]
            .iter()
            .enumerate()
        {
            assert!(rows[(i + 1, 6)].is_datetime());
            assert_eq!(
                rows[(i + 1, 6)].as_datetime().unwrap().to_string(),
                *expected
            );
            assert_eq!(groups[(1, i + 5)], rows[(i + 1, 6)]);
        }
        Ok(())
    }
}
