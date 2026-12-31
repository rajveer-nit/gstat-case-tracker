//! Collect only the dashboard section for the deliberately selected bench.
use crate::{Bench, Counts, Failure};
use anyhow::ensure;
use reqwest::{blocking::Client, redirect::Policy, Url};
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::Read,
    time::{Duration, SystemTime},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    schema: u32,
    pub version: u32,
    pub benches: Vec<Bench>,
    selectors: Selectors,
    labels: Labels,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selectors {
    options: String,
    section: String,
    heading: String,
    tile: String,
    label: String,
    value: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Labels {
    filed: Vec<String>,
    registered: Vec<String>,
    disposed: Vec<String>,
    pending: Vec<String>,
}

impl Labels {
    fn metrics(&self) -> [&Vec<String>; 4] {
        [&self.filed, &self.registered, &self.disposed, &self.pending]
    }
}

fn slug(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_path(path: &str) -> bool {
    path == "/" || path.strip_prefix('/').is_some_and(slug)
}

fn clean(s: &str) -> bool {
    !s.is_empty() && s == s.trim() && s.len() <= 160 && !s.chars().any(char::is_control)
}

impl Rules {
    pub fn validate(&self) -> anyhow::Result<()> {
        ensure!(
            self.schema == 1 && self.version > 0,
            "Incompatible configuration version"
        );
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        let mut paths = HashSet::new();
        for b in &self.benches {
            ensure!(
                slug(&b.id)
                    && ids.insert(&b.id)
                    && clean(&b.name)
                    && names.insert(b.name.to_lowercase()),
                "Invalid or repeated bench"
            );
            ensure!(
                valid_path(&b.path) && b.path != "/main" && paths.insert(&b.path),
                "Invalid or repeated GSTAT path"
            );
            ensure!(clean(&b.jurisdiction), "Missing jurisdiction");
            let principal = b.id == "principal";
            ensure!(
                principal == (b.path == "/")
                    && principal == b.jurisdiction.eq_ignore_ascii_case("principal")
                    && principal == b.name.eq_ignore_ascii_case("principal"),
                "Invalid Principal mapping"
            );
        }
        ensure!(
            self.benches.iter().any(|b| b.id == "principal"),
            "Missing Principal"
        );
        let mut unique = HashSet::new();
        for metric in self.labels.metrics() {
            ensure!(!metric.is_empty(), "Missing counter labels");
            for s in metric {
                ensure!(
                    clean(s) && unique.insert(normalized(s)),
                    "Invalid or ambiguous counter label"
                );
            }
        }
        let s = &self.selectors;
        for selector in [
            &s.options, &s.section, &s.heading, &s.tile, &s.label, &s.value,
        ] {
            ensure!(
                clean(selector) && Selector::parse(selector).is_ok(),
                "Invalid selector"
            );
        }
        Ok(())
    }
}

fn approved(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(url.host_str(), Some("gstat.gov.in" | "www.gstat.gov.in"))
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && valid_path(url.path())
}

pub fn client() -> anyhow::Result<Client> {
    let builder = Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .https_only(true)
        .user_agent("GSTAT-Case-Tracker/1.0")
        .redirect(Policy::custom(|a| {
            if a.previous().len() <= 3
                && approved(a.url())
                && a.previous()
                    .first()
                    .is_some_and(|url| url.path() == a.url().path())
            {
                a.follow()
            } else {
                a.stop()
            }
        }));
    #[cfg(target_os = "linux")]
    let builder = match std::env::var_os("GSTAT_INTERMEDIATE_PEM") {
        Some(path) => {
            builder.add_root_certificate(reqwest::Certificate::from_pem(&std::fs::read(path)?)?)
        }
        None => builder,
    };
    Ok(builder.build()?)
}

fn fail(code: &str, message: impl Into<String>) -> Failure {
    Failure {
        code: code.into(),
        message: message.into(),
        retry_after: None,
    }
}

fn page(client: &Client, path: &str) -> Result<String, Failure> {
    if !valid_path(path) {
        return Err(fail("config", "Invalid GSTAT path"));
    }
    let response = client
        .get(format!("https://gstat.gov.in{path}"))
        .send()
        .map_err(|e| {
            if e.is_timeout() {
                fail("timeout", "GSTAT request timed out")
            } else {
                fail("network", format!("GSTAT connection failed: {e}"))
            }
        })?;
    let status = response.status();
    if status.is_redirection() || !approved(response.url()) || response.url().path() != path {
        return Err(fail("identity", "Unexpected GSTAT redirect"));
    }
    if !status.is_success() {
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| {
                s.parse().ok().or_else(|| {
                    httpdate::parse_http_date(s)
                        .ok()?
                        .duration_since(SystemTime::now())
                        .ok()
                        .map(|d| d.as_secs() + 1)
                })
            });
        return Err(Failure {
            code: format!("http_{}", status.as_u16()),
            message: format!("GSTAT returned {status}"),
            retry_after,
        });
    }
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut body = String::new();
    let len = response
        .take(LIMIT + 1)
        .read_to_string(&mut body)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut {
                fail("timeout", "GSTAT response timed out")
            } else {
                fail("network", "Incomplete or invalid GSTAT response")
            }
        })?;
    if len as u64 > LIMIT {
        return Err(fail("invalid", "GSTAT response too large"));
    }
    Ok(body)
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn text(node: ElementRef<'_>) -> String {
    normalized(&node.text().collect::<String>())
}

// A static collector cannot run scripts or apply arbitrary stylesheets. Reject
// explicitly hidden data rather than accidentally concatenating two readings.
fn hidden(node: ElementRef<'_>) -> bool {
    matches!(
        node.value().name(),
        "script" | "style" | "template" | "noscript"
    ) || node.attr("hidden").is_some()
        || node.attr("style").is_some_and(|style| {
            let inline = style.to_ascii_lowercase().replace(char::is_whitespace, "");
            inline.contains("display:none") || inline.contains("visibility:hidden")
        })
}

fn selector(s: &str) -> Result<Selector, Failure> {
    Selector::parse(s).map_err(|_| fail("config", "Invalid CSS selector"))
}

fn one<'a>(
    mut nodes: impl Iterator<Item = ElementRef<'a>>,
    what: &str,
) -> Result<ElementRef<'a>, Failure> {
    let first = nodes
        .next()
        .ok_or_else(|| fail("missing", format!("Missing {what}")))?;
    if nodes.next().is_some() {
        return Err(fail("invalid", format!("Ambiguous {what}")));
    }
    Ok(first)
}

// Accept ungrouped digits, western grouping and Indian grouping. Never remove
// punctuation indiscriminately: e.g. "1,2" could be a decimal or a partial value.
fn count(input: &str) -> Option<u64> {
    let parts: Vec<_> = input.split(',').map(str::trim).collect();
    if parts
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    if parts.len() > 1 {
        let middle = &parts[1..parts.len() - 1];
        let western = parts[0].len() <= 3 && middle.iter().all(|s| s.len() == 3);
        let indian = parts[0].len() <= 2 && middle.iter().all(|s| s.len() == 2);
        if parts.last()?.len() != 3 || !(western || indian) {
            return None;
        }
    }
    // Keep integers exact in both the WebView and Excel, including subtotals.
    parts
        .concat()
        .parse::<u64>()
        .ok()
        .filter(|n| *n < 1_000_000_000_000)
}

fn parse(body: &str, rules: &Rules, bench: &Bench) -> Result<Counts, Failure> {
    let document = Html::parse_document(body);
    let s = &rules.selectors;
    let selected = one(
        document
            .select(&selector(&s.options)?)
            .filter(|o| o.attr("selected").is_some()),
        "selected bench",
    )?;
    let slug = if bench.path == "/" {
        "main"
    } else {
        bench.path.trim_start_matches('/')
    };
    if selected.attr("value") != Some(slug) {
        return Err(fail(
            "identity",
            "Selected GSTAT bench differs from request",
        ));
    }

    let heading = selector(&s.heading)?;
    let expected = format!("{} bench", normalized(&bench.name));
    let matches = |h: ElementRef<'_>| {
        let t = text(h);
        t.strip_prefix("gstat ").unwrap_or(&t) == expected
    };
    let section_selector = selector(&s.section)?;
    let mut sections = document
        .select(&section_selector)
        .filter(|node| node.select(&heading).any(matches));
    let section = sections
        .next()
        .ok_or_else(|| fail("identity", format!("Expected {} dashboard", bench.name)))?;
    if sections.next().is_some() || section.select(&heading).count() != 1 {
        return Err(fail("identity", "Ambiguous GSTAT dashboard"));
    }
    if hidden(section)
        || section
            .ancestors()
            .chain(section.descendants())
            .filter_map(ElementRef::wrap)
            .any(hidden)
    {
        return Err(fail("invalid", "Hidden content in GSTAT dashboard"));
    }

    let mut counts = [None; 4];
    let label = selector(&s.label)?;
    let value = selector(&s.value)?;
    let metrics = rules.labels.metrics();
    for tile in section.select(&selector(&s.tile)?) {
        let name = text(one(tile.select(&label), "counter label")?);
        let index = metrics
            .iter()
            .position(|aliases| aliases.iter().any(|alias| normalized(alias) == name))
            .ok_or_else(|| fail("missing", "Unrecognized GSTAT counter label"))?;
        let number = count(&text(one(tile.select(&value), "counter value")?))
            .ok_or_else(|| fail("invalid", format!("Invalid value for {name}")))?;
        if counts[index].replace(number).is_some() {
            return Err(fail("invalid", format!("Duplicate counter: {name}")));
        }
    }
    if let Some(i) = counts.iter().position(Option::is_none) {
        return Err(fail("missing", format!("Missing {}", metrics[i][0])));
    }
    Ok(counts.map(Option::unwrap))
}

pub fn fetch(client: &Client, rules: &Rules, bench: &Bench) -> Result<Counts, Failure> {
    parse(&page(client, &bench.path)?, rules, bench)
}

// Reconcile by URL slug. Long visible selector names may be truncated with
// ellipses. Never infer a new jurisdiction or overwrite a previously used ID.
fn roster(body: &str, rules: &Rules) -> Result<Vec<Bench>, Failure> {
    let document = Html::parse_document(body);
    let mut paths = HashSet::new();
    let mut extra = Vec::new();
    let mut ids: HashSet<_> = rules.benches.iter().map(|b| b.id.clone()).collect();
    for option in document.select(&selector(&rules.selectors.options)?) {
        let value = option.attr("value").unwrap_or_default();
        if !slug(value) {
            return Err(fail("invalid", "Invalid GSTAT selector entry"));
        }
        let path = if value == "main" {
            "/".into()
        } else {
            format!("/{value}")
        };
        if !paths.insert(path.clone()) {
            return Err(fail("invalid", "Repeated GSTAT selector entry"));
        }
        if !rules.benches.iter().any(|b| b.path == path) {
            let mut id = value.to_string();
            while !ids.insert(id.clone()) {
                id = format!("new-{id}")
            }
            let name = option.text().collect::<String>();
            let name = name
                .trim()
                .strip_suffix(" Bench")
                .unwrap_or_else(|| name.trim());
            let name = if !clean(name) || name.contains("...") {
                value
            } else {
                name
            };
            extra.push(Bench {
                id,
                name: name.into(),
                jurisdiction: String::new(),
                path,
            });
        }
    }
    if !paths.contains("/") {
        return Err(fail("missing", "GSTAT selector lacks Principal"));
    }
    let mut found: Vec<_> = rules
        .benches
        .iter()
        .filter(|b| paths.contains(&b.path))
        .cloned()
        .collect();
    found.extend(extra);
    Ok(found)
}

/// The homepage doubles as the Principal dashboard. A malformed counter
/// there should not prevent independent collection for the other benches.
pub fn discover_with_principal(
    client: &Client,
    rules: &Rules,
) -> Result<(Vec<Bench>, Result<Counts, Failure>), Failure> {
    let body = page(client, "/")?;
    let benches = roster(&body, rules)?;
    let principal = benches
        .iter()
        .find(|b| b.id == "principal")
        .ok_or_else(|| fail("config", "Missing Principal mapping"))?;
    let counts = parse(&body, rules, principal);
    Ok((benches, counts))
}

#[cfg(test)]
mod tests {
    use super::*;
    const FIXTURE: &str = include_str!("../fixtures/dashboard.html");
    fn rules() -> Rules {
        let rules: Rules = serde_json::from_str(include_str!("../rules.json")).unwrap();
        rules.validate().unwrap();
        rules
    }
    fn cuttack(r: &Rules) -> &Bench {
        r.benches.iter().find(|b| b.id == "cuttack").unwrap()
    }

    #[test]
    fn reordered_tiles_and_changed_wrapper() {
        let r = rules();
        assert_eq!(parse(FIXTURE, &r, cuttack(&r)), Ok([123456, 0, 37, 106]));
        for invalid in ["", "-1", "1,23", "2.2", "1,23,444,555", "12x", "1 2"] {
            assert_eq!(
                parse(&FIXTURE.replace("37", invalid), &r, cuttack(&r))
                    .unwrap_err()
                    .code,
                "invalid"
            );
        }
        for valid in ["1234567", "12,34,567", "1,234,567", "1, 234,567"] {
            assert_eq!(count(valid), Some(1234567))
        }
    }

    #[test]
    fn wrong_missing_ambiguous_or_error() {
        let r = rules();
        for html in [
            FIXTURE.replace("Cuttack Bench", "Delhi Bench"),
            FIXTURE.replace("cuttack", "delhi"),
            FIXTURE.replace("Total Cases Registered", ""),
            FIXTURE.replace("Total Cases Registered", "Total Cases Filed"),
            FIXTURE.replace("<p>Total Cases Pending</p>", ""),
            FIXTURE.replace("37", "37</span><span>39"),
            FIXTURE.replace("37", "37<i hidden>39</i>"),
            FIXTURE.replace("37", "<script>39</script>"),
            FIXTURE.replace("<span>37", "<span style='display: none'>37"),
            "<h1>Service unavailable</h1>".into(),
        ] {
            assert!(parse(&html, &r, cuttack(&r)).is_err());
        }
    }

    #[test]
    fn new_layout_can_be_repaired_by_signed_data() {
        let mut r = rules();
        let changed = FIXTURE
            .replace("statistics_bx", "metrics")
            .replace("Total Cases Pending", "Open Cases");
        assert!(parse(&changed, &r, cuttack(&r)).is_err());
        r.selectors.section = ".metrics ul".into();
        r.labels.pending.push("Open Cases".into());
        r.version += 1;
        r.validate().unwrap();
        assert_eq!(parse(&changed, &r, cuttack(&r)), Ok([123456, 0, 37, 106]));
    }

    #[test]
    fn reject_bad_rules_and_urls() {
        for path in [
            "//example.com",
            "https://example.com",
            "/a?b=1",
            "/../x",
            "/a#b",
            "/%2E",
            "/main",
        ] {
            let mut r = rules();
            r.benches[1].path = path.into();
            assert!(r.validate().is_err())
        }
        for url in [
            "http://gstat.gov.in",
            "https://gstat.gov.in.attacker.com",
            "https://a@gstat.gov.in",
            "https://gstat.gov.in:444",
        ] {
            assert!(!approved(&Url::parse(url).unwrap()))
        }
        let mut r = rules();
        r.labels.pending.push("total cases filed".into());
        assert!(r.validate().is_err());
        let mut r = rules();
        r.benches.push(r.benches[0].clone());
        assert!(r.validate().is_err());
    }

    #[test]
    fn selector_changes() {
        let r = rules();
        let found = roster(FIXTURE, &r).unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].id, "principal");
        assert_eq!(&found[1], cuttack(&r));
        assert_eq!(found[2].path, "/newtown");
        assert!(found[2].jurisdiction.is_empty());
        assert!(roster(&FIXTURE.replace("newtown", "cuttack"), &r).is_err());
    }

    #[test]
    #[ignore = "paced live requests to gstat.gov.in"]
    fn live_directory_and_counts() {
        let client = client().unwrap();
        let r = rules();
        let pause = || std::thread::sleep(Duration::from_secs(1));
        let (found, principal) = discover_with_principal(&client, &r).unwrap();
        eprintln!("principal: {:?}", principal.as_ref().unwrap());
        assert_eq!(found, r.benches, "Review selector changes");
        pause();
        let directory = Html::parse_document(&page(&client, "/state-bench").unwrap());
        let mut state = String::new();
        let mut paths = HashSet::new();
        let mut groups = 0;
        for row in directory.select(&selector(".principlebanchtable tbody tr").unwrap()) {
            let cells: Vec<_> = row.select(&selector("td").unwrap()).collect();
            if cells.len() == 5 {
                state = cells[1]
                    .text()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .to_lowercase();
                groups += 1;
            } else {
                assert_eq!(cells.len(), 2)
            }
            // Location is the penultimate cell. The last cell is a circuit sitting.
            let path = cells[cells.len() - 2]
                .select(&selector("a").unwrap())
                .next()
                .unwrap()
                .attr("href")
                .unwrap();
            assert!(paths.insert(path.to_owned()));
            let b = found.iter().find(|b| b.path == path).unwrap();
            assert_eq!(b.jurisdiction.to_lowercase(), state, "{path}");
        }
        assert_eq!(paths.len() + 1, found.len());
        eprintln!(
            "Verified {} State Bench locations in {groups} jurisdictions",
            paths.len()
        );
        let mut errors = Vec::new();
        for b in ["delhi", "cuttack"]
            .iter()
            .filter_map(|id| found.iter().find(|b| b.id == *id))
            .chain(
                found
                    .iter()
                    .filter(|b| !matches!(b.id.as_str(), "principal" | "delhi" | "cuttack")),
            )
        {
            pause();
            let result = fetch(&client, &r, b);
            eprintln!("{}: {:?}", b.id, result);
            if let Err(e) = result {
                let stop =
                    e.retry_after.is_some() || matches!(e.code.as_str(), "http_429" | "http_503");
                errors.push((&b.id, e));
                if stop {
                    break;
                }
            }
        }
        assert!(errors.is_empty(), "{errors:?}");
    }
}
