# GSTAT Case Tracker

A Windows 11 tray watchlist for the published filed, registered, disposed and pending counters on [GSTAT](https://gstat.gov.in/). This independent tool keeps its history on your PC. Jurisdiction totals sum published counters and may include overlapping cases.

## Using the app

Open the NSIS setup program from the Windows artifact of a successful [build](https://github.com/rajveer-nit/gstat-case-tracker/actions). The installer lacks a Windows publisher signature. Start with Windows is enabled on first launch. Close releases the window and keeps the tray collector running. Left-click the tray icon to reopen. Exit ends collection for this session. Sign-in restores the previous window or stays in the tray.

### Desktop widget and full table

The compact widget stays off the taskbar. Drag the header to position it and resize from the edges. GSTAT remembers its compact bounds.

- **Desktop** is the default. Other windows cover the widget. When you use Show Desktop (Win+D), the widget follows the desktop icons. Opening GSTAT from the tray temporarily brings it forward until you switch away. If the Explorer desktop cannot be detected, you can still reopen GSTAT from the tray.
- Click the pin beside GSTAT to switch to **On top**. The widget floats above ordinary apps until you unpin it. This setting survives a restart and is independent of pinned benches.
- **Expand table** opens the same watchlist as a full taskbar window, suspending the widget pin. **Compact view** restores the widget and its pin setting. Both share one collector. At Windows sign-in a visible watchlist starts compact.

Both views start with Principal, followed by pinned rows, then unpinned rows. All rows scroll together under the column headings. Use the up arrow in the toolbar to return to Principal.

Use the column headings to sort, then right-click a row to pin or move it. Drag the handles or use the arrow keys. Restore order recalls a saved manual arrangement. Individual and Grouped have independent pins and ordering. Search filters the display. Download saves both complete views as static Excel sheets from the displayed revision. The suggested filename uses the export time in IST, for example `GSTAT_261231_182211.xlsx` for 31 December 2026 at 18:22:11.

Hover or focus a row for its timestamp in IST. A rose dot marks older readings. A dash means unavailable. A group with a missing reading has no subtotal. Refresh runs at launch, on resume, hourly and on request. Overlapping requests join the active run. Transient failures get two retries. Times advance only on a successful collection.

## Development

Use Node 22, npm and stable Rust. Windows builds require MSVC C++ build tools, the Windows SDK and WebView2. On Linux the core tests require a C compiler, pkg-config and OpenSSL development headers.

```sh
npm ci
npm run build
npm test
npx playwright install chromium --only-shell
npm run test:ui
cargo test --manifest-path src-tauri/Cargo.toml --locked
# Optional paced network check against the live directory and each bench
cargo test --manifest-path src-tauri/Cargo.toml live_directory_and_counts -- --ignored --nocapture
# On Windows
npm run tauri -- dev
npm run tauri -- build --bundles nsis
```

The Linux live check accepts GSTAT_INTERMEDIATE_PEM pointing to a separately verified GlobalSign intermediate certificate when the site omits it. Keep TLS verification enabled. The Windows client uses native TLS.

## Signed configuration

The client checks [GitHub raw JSON](https://raw.githubusercontent.com/rajveer-nit/gstat-case-tracker/main/publication/rules.json) daily and on structural failures. It needs no account or deployment service. It accepts a bounded JSON envelope containing base64 rules and an Ed25519 signature over the exact decoded bytes. Redirects are disabled for this download. The app validates schema, increasing version, allowed GSTAT destinations, mappings and labels. It trials Principal, Delhi and Cuttack before switching the active SQLite setting. Settings also accepts the same signed file manually.

To update, edit the example and bundled source in `src-tauri/rules.json`, keep stable IDs across renames and increment version. Run `python3 scripts/sign.py /private/path/ed25519.pem` with OpenSSL 3 and the matching private key outside the checkout. Run the tests and live check above. Commit the source and `publication/rules.json` together to main. Never commit a private key. Keep an encrypted offline backup of it. Key replacement requires a new trusted client build.

Invalid updates leave existing rules in place. The client loads the highest valid version among bundled, previous and active rules offline. If a signed update passes trials but breaks other benches, publish the last working content with a higher version. For emergency offline recovery, exit and back up first, then remove only the active_rules setting from the settings table with SQLite. Use a corrected higher version before reconnecting.

## Local history

After tray Exit, copy the entire `%LOCALAPPDATA%\\in.rajveer.gstat` directory to private storage. To restore, exit, preserve a copy of the current folder, and restore the backup to the same path. The SQLite file is `history.sqlite`. Excel exports contain a snapshot only.

The database stores UTC milliseconds, immutable figure changes, per-attempt UUIDs, mappings, source, run versions, errors and settings. Gaps while the PC is off remain unknown. Do not publish backups or logs.
