<p align="center">
  <img src="crates/ui/ui-kit/assets/brand/arro-data.svg" width="112" alt="Arro Data logo">
</p>

<h1 align="center">Arro Data</h1>

<p align="center">
  <b>A fast, native, open-source SQL client &amp; database IDE built with Rust and GPUI.</b><br>
  Keyboard-first DataGrip-style workflow, GPU-rendered interface, and direct JDBC support across your databases.
</p>

<p align="center">
  <a href="https://github.com/PabloSensei/arro-data/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/PabloSensei/arro-data?include_prereleases&label=release&color=EA580C"></a>
  <a href="https://github.com/PabloSensei/arro-data/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/PabloSensei/arro-data/total?color=EA580C"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-1F1F23"></a>
  <img alt="Platform: Windows 11, Linux x86-64, macOS" src="https://img.shields.io/badge/platform-Windows%2011%20%C2%B7%20Linux%20%C2%B7%20macOS-1F1F23">
  <a href="https://github.com/sponsors/PabloSensei"><img alt="Sponsor" src="https://img.shields.io/badge/sponsor-%E2%99%A5-EA580C"></a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="GPUI" src="https://img.shields.io/badge/GPUI-GPU%20Rendered-1F1F23?style=for-the-badge">
  <img alt="PostgreSQL" src="https://img.shields.io/badge/PostgreSQL-4169E1?style=for-the-badge&logo=postgresql&logoColor=white">
  <img alt="MySQL" src="https://img.shields.io/badge/MySQL-4479A1?style=for-the-badge&logo=mysql&logoColor=white">
  <img alt="SQLite" src="https://img.shields.io/badge/SQLite-003B57?style=for-the-badge&logo=sqlite&logoColor=white">
  <img alt="H2" src="https://img.shields.io/badge/H2-1F1F23?style=for-the-badge">
  <img alt="JDBC" src="https://img.shields.io/badge/JDBC-EA580C?style=for-the-badge&logo=openjdk&logoColor=white">
</p>

<p align="center">
  <a href="https://pablosensei.github.io/arro-data/"><b>Website</b></a> ·
  <a href="https://github.com/PabloSensei/arro-data/releases/latest"><b>Download</b></a> ·
  <a href="#features">Features</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#requirements">Requirements</a> ·
  <a href="#building-from-source">Build from source</a> ·
  <a href="https://github.com/PabloSensei/arro-data/issues/new">Report a bug</a>
</p>

<p align="center">
  <img src=".github/readme-data/hero.png" alt="Arro Data: Database Explorer on the left with connected H2, PostgreSQL and SQLite sources, multi-console SQL editor with target database picker, and full-width bottom query results dock" width="100%">
</p>

> [!NOTE]
> **Arro Data is in early preview (`0.1.0`).** Core features work end to end, while UI polish and dialect edge cases are actively improving. Bug reports and feedback are welcome.

## Why Arro Data

- **Native & responsive.** Written in Rust with a GPU-accelerated interface on GPUI — no Electron, no bundled browser engine, and instant startup.
- **No project boilerplate.** Opens straight into your data sources, SQL consoles, table grids, and results dock without forcing a workspace or IDE project setup.
- **Never blocks the UI thread.** Queries, schema introspection, exports, and backup tools execute asynchronously in isolated worker sessions with cancellation support.
- **Familiar DataGrip ergonomics.** Side Database Explorer, multi-console tabs with database/schema pickers, bottom query results dock, inline table editor, and modal DDL designers.
- **Automatic driver management.** Connects to **PostgreSQL**, **MySQL**, **MariaDB**, **SQLite**, **H2**, **Oracle**, and **SQL Server** via JDBC, with automatic driver downloads from Maven Central.

## Features

- **Database Explorer**
  - Browse multiple connections and all accessible databases on a server with automatic background list refresh.
  - Expand schemas, tables, views, columns, primary keys, foreign keys, and indexes without locking up on large schemas.
  - Fast table name filtering (`Ctrl+F`), double-click on a table to open its data directly, and secure credential storage via system keyring (plus `0600` local fallback vault on Linux environments without `secret-service`).

- **SQL Consoles & Database Routing**
  - Syntax highlighting, schema-aware autocomplete, live formatting (`Ctrl+Alt+L` with undo), parameterized query prompts, and `Explain Plan` tree view.
  - Open multiple consoles per data source (`console`, `console 2`, …) with quick console switching directly from the toolbar or editor bar.
  - Explicit **Target Database** and **Schema** selectors route queries, explains, transactions (`Auto-commit` / manual `Commit` & `Rollback`), and data tabs to the selected database on the server.

- **Bottom Results Dock & In-Grid Tools**
  - Full-width tabbed query results below the console showing source, target database, schema, row count, and timing.
  - Client-side instant result filtering (`Ctrl+F`), `Load More` pagination, pinning result tabs, JSON-aware **Value Viewer** (double-click or `View Value…`), and context actions: **Copy Cell**, **Copy Row (TSV)**, **Copy as JSON**, and **Copy WHERE Condition**.
  - Export modal for `CSV`, `TSV`, `Markdown`, `JSON`, and `SQL INSERT` statements.

- **Data Editor**
  - In-place cell editing with staged diffs, `Submit` / `Revert`, server-side sorting and `WHERE` filtering, **Transpose** view, side **Value Editor**, and live selection statistics (`Sum` / `Avg`).

- **Schema Management, Table Designer & Quick Documentation**
  - Modal dialogs with live SQL preview to **Create**, **Rename** (`Shift+F6`), and **Drop** (`Force` / `Cascade`) databases, schemas, and tables, including dialect options (`Owner` / `Encoding` / `Template` on PostgreSQL, `Charset` / `Collation` on MySQL).
  - Full **Modify Table…** designer with dedicated tabs for Columns, Keys, Foreign Keys, Indexes, and live `ALTER TABLE` SQL preview.
  - **Quick Documentation** (`Ctrl+Q`) inspecting columns (`PK`, `NOT NULL`, `FK` links), indexes, foreign keys, and full formatted `DDL Preview`.
  - **SQL Scripts** submenu generating `CREATE TABLE` DDL and `SELECT` / `INSERT` / `UPDATE` / `DELETE` templates, plus `Truncate` and `Duplicate Data Source`.

- **Persistent Query History**
  - Searchable **Query History** modal (`Ctrl+Alt+H`) backed by disk storage with live query search, filters by source / starred / errors, full SQL preview, and one-click `Paste to Console` or `Open in New Console`.

- **Backup & Restore**
  - Integrated modal dialogs for `pg_dump`, `pg_restore`, `psql`, `mysqldump`, and `mysql` with auto-detection, live sanitized command preview (passwords passed strictly via environment variables), streaming logs, and cancellation.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Enter` | Execute statement or selection in SQL Console |
| `Ctrl+Alt+L` | Format SQL |
| `Alt+Shift+E` | Explain Plan |
| `Ctrl+Q` | Quick Documentation (structure & DDL) |
| `Ctrl+Alt+H` | Open Query History |
| `Ctrl+F` | Filter tables in Explorer / filter rows in Results |
| `Shift+F6` | Rename database, schema, or table |
| `Enter` / Double-click | Open table data |
| `Escape` | Close active modal dialog or popup |

## Requirements

- **JDK 17 or newer** (JDK 25 recommended) to run the bundled JDBC helper (`helpers/ide-db-helper.jar`). If no JDK is detected on launch, Arro Data provides a one-click download link and re-check without restarting.
- **Linux build dependencies** (when building from source):
  `libfontconfig1-dev`, `libwayland-dev`, `libx11-dev`, `libxcb1-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`.

## Building from Source

```bash
# 1. Build the Arro Data binary
cargo build --release -p arro-data

# 2. Build the JDBC helper jar next to the binary
mkdir -p target/release/helpers target/db-helper-classes
javac --release 17 -d target/db-helper-classes helpers/db-helper/src/ide/db/*.java
jar --create --file target/release/helpers/ide-db-helper.jar -C target/db-helper-classes .
```

Run the application:

```bash
./target/release/arro-data
```

## License

Arro Data is free software licensed under the **GNU General Public License v3.0 or later** (`GPL-3.0-or-later`). See [LICENSE](LICENSE) for full license text and [dist/licenses](dist/licenses) for bundled third-party notices.
