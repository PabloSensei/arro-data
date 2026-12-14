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
> **Arro Data `0.2.0`** brings full DataGrip-style ergonomics on native Rust + GPUI: visual ER diagrams, schema & result diffing, CSV/TSV/JSON data import & test data generation, column profiling, `Ctrl+Enter` statement scope chooser, saved queries library, and Read-Only production safety. Bug reports and feedback are welcome.

## Why Arro Data

- **Native & responsive.** Written in Rust with a GPU-accelerated interface on GPUI — no Electron, no bundled browser engine, and instant startup.
- **No project boilerplate.** Opens straight into your data sources, SQL consoles, table grids, and results dock without forcing a workspace or IDE project setup.
- **Never blocks the UI thread.** Queries, schema introspection, exports, and backup tools execute asynchronously in isolated worker sessions with cancellation support.
- **Familiar DataGrip ergonomics.** Side Database Explorer, multi-console tabs with database/schema pickers, bottom query results dock, inline table editor, and modal DDL designers.
- **Automatic driver management.** Connects to **PostgreSQL**, **MySQL**, **MariaDB**, **SQLite**, **H2**, **Oracle**, and **SQL Server** via JDBC, with automatic driver downloads from Maven Central.

## Features

- **Database Explorer & Safety**
  - Browse multiple connections and all accessible databases on a server with automatic background list refresh, or jump directly to any table, view, or column across all sources with **Go to Object** fuzzy search.
  - Expand schemas, tables, views, columns, primary keys, foreign keys, and indexes without locking up on large schemas.
  - Mark production sources with **Environment Color Tags** (`Red`, `Amber`, `Green`, `Blue`, `Purple`) and **Read-only Mode** — mutating statements (`INSERT`, `UPDATE`, `DELETE`, `DROP`, `TRUNCATE`, `ALTER`) require explicit confirmation before running.
  - Portable **Export / Import Data Sources** JSON bundles (strictly excluding passwords) and secure credential storage via system keyring (plus `0600` local fallback vault on Linux environments without `secret-service`).

- **SQL Consoles, Smart Completion & Database Routing**
  - Schema-aware SQL completion for CTEs (`WITH`), foreign-key `JOIN ... ON` suggestions, `INSERT`/`UPDATE` columns, plus built-in dialect-aware **SQL Snippets**, live formatting (`Ctrl+Alt+L` with undo), parameterized prompts, and `Explain Plan` tree view.
  - DataGrip-style **`Ctrl+Enter` Statement Chooser**: when a console has nested subqueries/CTEs or multiple statements, pick whether to execute the inner subquery, the statement at caret, or all statements in the script.
  - Open, rename, duplicate, and switch between multiple consoles per source (`console`, `console 2`, …), plus a persistent **Saved Queries & Bookmarks** library with folders and instant search.
  - Explicit **Connection → Database → Schema** selectors right on consoles and project `.sql` files, routing queries, transactions (`Auto-commit` / manual `Commit` & `Rollback`), and data tabs to the chosen server database.

- **Bottom Results Dock, Analytics & Result Diff**
  - Full-width tabbed query results dock with **Result Limit** selector (`100`, `500`, `1 000`, `5 000`, `All rows`), `Load More` pagination, pinned result tabs, and **Transpose Result Table**.
  - Client-side instant result filtering (`Ctrl+F`), **Column Statistics…** profiling (`Total`, `Non-null`, `Null %`, `Distinct`, `Min`/`Max`/`Sum`/`Avg`, and clickable top values), JSON-aware **Value Viewer**, **Compare Results…** row/cell diffing with Markdown export, and **Copy As** (`CSV`, `TSV`, `Markdown`, `SQL INSERT`, `JSON`).

- **Data Editor & Generators**
  - In-place cell editing with staged diffs, **Clone Row** (`Ctrl+D`), **Filter by Value**, `Submit` / `Revert`, server-side sorting and `WHERE` filtering, **Transpose** view, **Column Statistics…**, side **Value Editor**, and live selection aggregates (`Sum` / `Avg`).
  - **Import Data from File…** (`CSV` / `TSV` / `JSON` auto-mapped to table columns in batches) and **Generate Test Data…** (`DataGeneratorDialog` with realistic per-column generators).

- **ER Diagrams, Schema Compare & Table Designer**
  - Visual interactive **ER Diagram** tab generated from foreign keys with zoom, pan, relation highlighting, and **Mermaid ER** export.
  - **Schema & Table Compare…** diffing tables, columns, indexes, and foreign keys between databases/schemas with generated **Migration SQL**.
  - Modal designers with live SQL preview to **Create**, **Rename** (`Shift+F6`), and **Drop** (`Force` / `Cascade`) databases, schemas, and tables, **Modify Table…** (Columns, Keys, Foreign Keys, Indexes), **Quick Documentation** (`Ctrl+Q`), and **SQL Scripts**.

- **Persistent Query History**
  - Searchable **Query History** modal (`Ctrl+Alt+H`) backed by disk storage with live query search, filters by source / starred / errors, full SQL preview, and one-click `Paste to Console` or `Open in New Console`.

- **Backup & Restore**
  - Integrated modal dialogs for `pg_dump`, `pg_restore`, `psql`, `mysqldump`, and `mysql` with auto-detection, live sanitized command preview (passwords passed strictly via environment variables), streaming logs, and cancellation.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Enter` | Execute statement, selection, or choose scope in SQL Console |
| `Ctrl+Alt+L` | Format SQL |
| `Alt+Shift+E` | Explain Plan |
| `Ctrl+Q` | Quick Documentation (structure & DDL) |
| `Ctrl+Alt+H` | Open Query History |
| `Ctrl+F` | Filter tables in Explorer / filter rows in Results |
| `Ctrl+D` | Clone selected row in Data Editor |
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
