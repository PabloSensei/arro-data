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
> **Arro Data `0.9.1`** is a reliability and performance audit release: schema reading errors no longer leave **Reading the schema…** stuck and keep cached tables; connections appear immediately at startup while schema caches load in the background as compact JSON; Undo/Redo memory is capped (100 steps / 16 MiB) and clipboard paste clones the data model once; Search Everywhere caches database objects and consoles across keystrokes; the **SQL Consoles** panel reuses its snapshot until connections or tabs change. Saved query editing, SQL Consoles search, and multi-row Delete/Clone from 0.9.0 remain included. Bug reports and feedback are welcome.

## Why Arro Data

- **Native & responsive.** Written in Rust with a GPU-accelerated interface on GPUI — no Electron, no bundled browser engine, and instant startup.
- **No project boilerplate.** Opens straight into your data sources, SQL consoles, table grids, and results dock without forcing a workspace or IDE project setup.
- **Never blocks the UI thread.** Queries, schema introspection, exports, and backup tools execute asynchronously in isolated worker sessions with cancellation support.
- **Familiar DataGrip ergonomics.** Side Database Explorer, multi-console tabs with database/schema pickers, bottom query results dock, inline table editor, and modal DDL designers.
- **Automatic driver management.** Connects to **PostgreSQL**, **MySQL**, **MariaDB**, **SQLite**, **H2**, **Oracle**, and **SQL Server** via JDBC, with automatic driver downloads from Maven Central.

## Features

- **Database Explorer & Safety**
  - Browse multiple connections and all accessible databases on a server with automatic background list refresh, or jump directly to any table, view, or column across all sources with **Go to Object** fuzzy search.
  - Type over the focused tree to filter it with smart matching (fuzzy, token, and camelCase aware, so `test_table` finds `TEST_DATA_BASE_TABLE`); the best match is listed first and highlighted, `Enter` opens it, and `Escape` lists the whole tree again.
  - Source schemas are cached per connection in the state folder: expanding a connection shows its last known tables immediately while a fresh schema is read in the background, and **Refresh Schema** (`F5`) keeps the current tables on screen until the new reading is complete.
  - **Search Everywhere** on `Double Shift` groups tables, views, columns, schemas, and databases under **Database**, and all SQL consoles of every source under **SQL Consoles** (matching console or source names; `Enter` opens or switches to the console), next to files, classes, symbols, actions, and settings.
  - Expand schemas, tables, views, columns, primary keys, foreign keys, and indexes without locking up on large schemas; rename or drop indexes from the tree.
  - Source context menu actions **Connect**, **Disconnect**, **Refresh Schema**, **Copy Name**, and **Copy URL**, `F5` to refresh the schema, and a **Keyboard Shortcuts** window listing the keys of the Database tool, SQL console, and data grid.
  - Manage databases, schemas, tables, and indexes from the keyboard: `Shift+F6` renames the selected object (`Rename Database…`, `Rename Schema…`, `Rename Table…`) and `Delete` opens `Drop Database…`, `Drop Schema…`, `Drop Table`/`Drop View`, or `Drop Index…` with SQL preview; schema and table actions run in the database of the selected node.
  - Database and schema context menus offer **New Query Console** and **Open Console** routed to the database of the selected node.
  - **Import DataGrip Consoles…** from the source context menu or from the startup notice (`Import…`): pick the found DataGrip consoles, choose the target source, and consoles already imported are not offered again.
  - **Import DataGrip Data Sources…** from the source menu (or Find Action `database.import_datagrip_sources`): imports JDBC URLs, user names, and database products from DataGrip's `dataSources.xml` without passwords; already present connections are skipped, and imported sources are mapped by UUID so DataGrip consoles target the right connection automatically. A startup notice offers importing pending DataGrip data sources, and DataGrip connections matching existing project connections are mapped automatically.
  - Mark production sources with **Environment Color Tags** (`Red`, `Amber`, `Green`, `Blue`, `Purple`) and **Read-only Mode** — mutating statements (`INSERT`, `UPDATE`, `DELETE`, `DROP`, `TRUNCATE`, `ALTER`) require explicit confirmation before running.
  - Portable **Export / Import Data Sources** JSON bundles (strictly excluding passwords) and secure credential storage via system keyring (plus `0600` local fallback vault on Linux environments without `secret-service`).

- **SQL Consoles, Smart Completion & Database Routing**
  - Schema-aware SQL completion for CTEs (`WITH`), foreign-key `JOIN ... ON` suggestions, `INSERT`/`UPDATE` columns, plus built-in dialect-aware **SQL Snippets**, live formatting (`Ctrl+Alt+L` with undo), parameterized prompts, **Explain Plan** tree view, and **Explain Analyze** with actual time, rows, and buffers for PostgreSQL/MySQL/MariaDB/H2.
  - **Go to Object** on the identifier under the caret of a console or `.sql` file (opens table data or quick documentation of a column), and **Generate JOIN Query** built from the incoming and outgoing foreign keys of a table.
  - **DataGrip-style `Ctrl+Enter` Statement Chooser**: when a console has nested subqueries/CTEs or multiple statements, pick whether to execute the inner subquery, the statement at caret, or all statements in the script. The **Ask which statement to run on Ctrl+Enter** setting (`sql_execute_choose`, Settings → Database) can be turned off to run the statement at caret immediately without the chooser.
  - **Run Script** button in the SQL console toolbar and `.sql` file bar runs every statement in the script without the `StatementChooserModal`, respecting `Stop Run SQL Script at the first error`, the row limit, and the Read-Only guard; `Ctrl+Enter` remains for the statement at the caret or a selection. **Clear Results** in the console toolbar removes the finished result tabs of the selected source and database.
  - Open, rename, duplicate, and switch between multiple consoles per source (`console`, `console 2`, …), **Local History…** snapshots of console text on every run with restore, plus a persistent **Saved Queries & Bookmarks** library with folders, instant search, and **Edit** to rename or move a saved query while keeping its entry.
  - The **SQL Consoles** tool window on the left stripe lists **all consoles of every source** (open and closed), highlights the active console, opens a closed console on click, filters consoles by name, and offers **`+ New Console`** and **`Import DataGrip…`** buttons; right-clicking a console opens **Open**, **Rename Console…**, **Duplicate Console**, **Delete Console**, and **Local History…**.
  - Right-clicking a SQL console or `.sql` file opens a SQL group in the editor context menu: **Execute** (`Ctrl+Enter`), **Run SQL Script**, **Explain Plan**, **Explain Analyze**, **Format SQL**, **Go to Object**, **Saved Queries…**, and **Query History…**.
  - Explicit **Connection → Database → Schema** selectors right on consoles and project `.sql` files, routing queries, transactions (`Auto-commit` / manual `Commit` & `Rollback`), and data tabs to the chosen server database.

- **Bottom Results Dock, Analytics & Result Diff**
  - Full-width tabbed query results dock with **Result Limit** selector (`100`, `500`, `1 000`, `5 000`, `All rows`, defaulting to the **Max rows per query result** setting), `Load More` pagination, pinned result tabs, **Transpose Result Table**, and a **Chart** view for category/value columns.
  - Client-side instant result filtering (`Ctrl+F`), **Column Statistics…** profiling (`Total`, `Non-null`, `Null %`, `Distinct`, `Min`/`Max`/`Sum`/`Avg`, and clickable top values), JSON-aware **Value Viewer**, **Compare Results…** row/cell diffing with Markdown export, **Copy As** (`CSV`, `TSV`, `Markdown`, `SQL INSERT`, `JSON`, `HTML`), and result column header actions to **Hide Column**, **Show All Columns**, or **Copy Column Name**.

- **Data Editor & Generators**
  - In-place cell editing with staged diffs, **Clone Row** (`Ctrl+D`), **Delete Row** for one row or all rows selected by their numbers (`Shift+click`, drag, or the corner), **Paste** (`Ctrl+V` or the cell context menu) of a TSV block from the clipboard starting at the selected cell (extra clipboard lines become new rows), **Undo/Redo** (`Ctrl+Z`, `Ctrl+Shift+Z`/`Ctrl+Y`, or toolbar buttons) for cell edits, paste, row add/clone/delete, and **Revert**, **Filter by Value**, `Submit` / `Revert`, server-side sorting and `WHERE` filtering (multi-column sort with `Shift+click` on headers, **Clear Sort**), **Go to Row…** (`Ctrl+G`, can jump to a row on another page), **Go to Referenced Row**, **Find Referencing Rows**, **Transpose** view, **Column Statistics…**, side **Value Editor**, and live selection aggregates (`Sum` / `Avg`).
  - Column header resize by dragging the right edge, double-click to auto-fit a column, hide/show data grid columns (**Hide Column** / **Show All Columns**), **Select in Database Tree**, **Import Data from File…** (`CSV` / `TSV` / `JSON` auto-mapped to table columns in batches), and **Generate Test Data…** (`DataGeneratorDialog` with realistic per-column generators).

- **ER Diagrams, Schema Compare & Table Designer**
  - Visual interactive **ER Diagram** tab generated from foreign keys with zoom, pan, relation highlighting, and **Mermaid ER** export.
  - **Schema & Table Compare…** diffing tables, columns, indexes, and foreign keys between databases/schemas with generated **Migration SQL**.
  - Modal designers with live SQL preview to **Create**, **Rename** (`Shift+F6`), and **Drop** (`Force` / `Cascade`) databases, schemas, and tables, **Modify Table…** (Columns, Keys, Foreign Keys, Indexes), **New Table…**, **New View…**, **New Sequence…**, **New Function…** / **New Procedure…**, **New Trigger…**, **New Index…**, **Rename Index…** / **Drop Index…**, **Quick Documentation** (`Ctrl+Q`), and **SQL Scripts** (including **Generate JOIN Query**).
  - **Rows per page** and **Max rows per query result** are separate settings under Settings → Database: table data pages use `database_page_rows`, while SQL console and script results use `sql_result_rows`.

- **Persistent Query History**
  - Searchable **Query History** modal (`Ctrl+Alt+H`) backed by disk storage with live query search, filters by source / starred / errors, full SQL preview, one-click `Paste to Console` or `Open in New Console`, and per-entry **Copy SQL** / **Delete Query**.

- **Automatic Updates**
  - Built-in in-place updater on Windows and Linux checks `PabloSensei/arro-data` GitHub Releases automatically and via `Help → Check for Updates…`, verifies the release archive's SHA-256, replaces the installed files and restarts; package-managed installs get a link to the release page. Automatic checks can be switched off in Settings, and macOS has no release archive and says so.

- **Backup & Restore**
  - Integrated modal dialogs for `pg_dump`, `pg_restore`, `psql`, `mysqldump`, and `mysql` with auto-detection, live sanitized command preview (passwords passed strictly via environment variables), streaming logs, and cancellation.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+Enter` | Execute statement, selection, or choose scope in SQL Console / submit changes in Data Editor |
| `Ctrl+Alt+L` | Format SQL |
| `Alt+Shift+E` | Explain Plan |
| `Ctrl+F2` | Stop running statement or script |
| `Ctrl+Shift+F10` | Open console for the selected source |
| `Double Shift` | Search Everywhere: files, symbols, database objects, actions, and settings |
| `F5` | Refresh schema in Database Explorer / refresh data in Data Editor |
| `Ctrl+R` | Refresh data in Data Editor |
| `Ctrl+G` | Go to Row… in Data Editor |
| `Ctrl+Q` | Quick Documentation (structure & DDL) |
| `Ctrl+Alt+H` | Open Query History |
| `Ctrl+F` | Filter tables in Explorer / filter rows in Results |
| `Ctrl+D` | Clone selected row in Data Editor |
| `Alt+Insert` | New data source in Explorer / add row in Data Editor |
| `Ctrl+Delete` | Delete selected row in Data Editor |
| `Ctrl+Alt+N` | Set NULL in Data Editor |
| `Shift+F6` | Rename database, schema, or table |
| `Enter` / Double-click | Open table data / edit cell |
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
