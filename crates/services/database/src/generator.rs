//! Test rows of a table: the generator of each column, the rows it produces and the
//! `INSERT` statements that write them.
//!
//! A plan is a plain value, and the rows are a plain function of it and of its seed, so the
//! window can show the first rows before anything is written and the same seed always gives
//! the same data. The random numbers come from a SplitMix64 of this file: the product adds no
//! dependency for the generator. A value becomes a literal of the dialect through the kind
//! of its column, as the grid writes a cell.

use crate::data::{Dialect, TableRef, insert_literal};
use crate::protocol::Value;
use crate::schema::{Column, ColumnKind, Table};

/// The seed of a plan the user has not chosen one for.
pub const DEFAULT_SEED: u64 = 0x5EED_1A2B_3C4D_5E6F;
/// How many rows one `INSERT` statement of a default plan carries.
pub const DEFAULT_BATCH_SIZE: usize = 100;
/// The day the recent timestamps count back from: 2024-01-01, in days since 1970-01-01.
/// A fixed day keeps a seed deterministic, which the preview of the dialog relies on.
const RECENT_DAY: i64 = 19_723;
/// How many days a recent timestamp spreads over.
const RECENT_DAYS: u64 = 365;

/// What one column of a generated row holds.
#[derive(Clone, Debug, PartialEq)]
pub enum GeneratorKind {
    /// The column is not written: an identity key, or a column the user turned off.
    Skip,
    Sequence {
        start: i64,
        step: i64,
    },
    IntRange {
        min: i64,
        max: i64,
    },
    DecimalRange {
        min: f64,
        max: f64,
        scale: usize,
    },
    Boolean,
    Uuid,
    FullName,
    Email,
    City,
    Phone,
    TimestampRecent,
    /// One of the values of the list, such as the states of an order.
    EnumChoice(Vec<String>),
    /// `prefix` and a number, such as `country_0042`.
    TextPattern {
        prefix: String,
    },
}

impl GeneratorKind {
    /// The name of the generator, as the dialog shows it.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Skip => "Skip",
            Self::Sequence { .. } => "Sequence",
            Self::IntRange { .. } => "Integer",
            Self::DecimalRange { .. } => "Decimal",
            Self::Boolean => "Boolean",
            Self::Uuid => "UUID",
            Self::FullName => "Full Name",
            Self::Email => "Email",
            Self::City => "City",
            Self::Phone => "Phone",
            Self::TimestampRecent => "Recent Timestamp",
            Self::EnumChoice(_) => "Enum",
            Self::TextPattern { .. } => "Text",
        }
    }

    /// Whether two generators are of the same kind, whatever their bounds and values. The
    /// dialog cycles the kinds of a column by this.
    pub fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }

    fn is_skip(&self) -> bool {
        matches!(self, Self::Skip)
    }
}

/// One column of a plan and the generator that fills it.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnGenerator {
    pub column: String,
    pub kind: GeneratorKind,
    /// How many rows of a nullable column are `NULL`, from 0 to 100.
    pub null_percent: u8,
    pub nullable: bool,
    pub primary_key: bool,
}

/// What a dialog asks for: how many rows, with which seed, how many rows per statement.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratorPlan {
    pub row_count: usize,
    pub seed: u64,
    pub batch_size: usize,
    pub columns: Vec<ColumnGenerator>,
}

/// The generator a column starts with: a name that says what the column holds wins, and the
/// kind of the column decides otherwise. An integer key is `Skip`, so that a generated row
/// does not fight the identity of the table; the dialog lets the user change it to a
/// sequence. Every other column that does not allow `NULL` gets a generator.
pub fn infer_column_generator(column: &Column) -> ColumnGenerator {
    let name = column.name.to_ascii_lowercase();
    let text_kind = matches!(column.kind, ColumnKind::Text | ColumnKind::Other);
    let numeric_kind = matches!(column.kind, ColumnKind::Decimal | ColumnKind::Number);
    let temporal_kind = matches!(
        column.kind,
        ColumnKind::Date | ColumnKind::Time | ColumnKind::Timestamp
    );

    let kind = if column.primary_key && column.kind == ColumnKind::Integer {
        GeneratorKind::Skip
    } else if text_kind && name.contains("email") {
        GeneratorKind::Email
    } else if text_kind && name.contains("name") {
        GeneratorKind::FullName
    } else if text_kind && name.contains("city") {
        GeneratorKind::City
    } else if text_kind && name.contains("phone") {
        GeneratorKind::Phone
    } else if text_kind && (name.contains("uuid") || name.contains("guid")) {
        GeneratorKind::Uuid
    } else if text_kind
        && (name.contains("status") || name.contains("tier") || name.contains("state"))
    {
        GeneratorKind::EnumChoice(
            ["active", "pending", "closed"]
                .iter()
                .map(|value| (*value).to_owned())
                .collect(),
        )
    } else if numeric_kind
        && (name.contains("price") || name.contains("amount") || name.contains("total"))
    {
        GeneratorKind::DecimalRange {
            min: 1.,
            max: 1_000.,
            scale: 2,
        }
    } else if temporal_kind && (name.contains("created") || name.contains("updated")) {
        GeneratorKind::TimestampRecent
    } else {
        match column.kind {
            ColumnKind::Integer => GeneratorKind::IntRange { min: 1, max: 1_000 },
            ColumnKind::Decimal | ColumnKind::Number => GeneratorKind::DecimalRange {
                min: 0.,
                max: 1_000.,
                scale: 2,
            },
            ColumnKind::Boolean => GeneratorKind::Boolean,
            ColumnKind::Date | ColumnKind::Time | ColumnKind::Timestamp => {
                GeneratorKind::TimestampRecent
            }
            ColumnKind::Text | ColumnKind::Other => GeneratorKind::TextPattern {
                prefix: format!("{name}_"),
            },
            ColumnKind::Binary => GeneratorKind::Skip,
        }
    };
    ColumnGenerator {
        column: column.name.clone(),
        kind,
        null_percent: 0,
        nullable: column.nullable,
        primary_key: column.primary_key,
    }
}

/// The plan of a table the user has not changed: one generator per column. A key of more
/// than one column is written by a sequence, because skipping all of its parts would leave
/// the statement without a key.
pub fn default_plan(table: &Table, row_count: usize) -> GeneratorPlan {
    let mut columns: Vec<ColumnGenerator> =
        table.columns.iter().map(infer_column_generator).collect();
    let key_count = table
        .columns
        .iter()
        .filter(|column| column.primary_key)
        .count();
    if key_count > 1 {
        for generator in &mut columns {
            if generator.primary_key && generator.kind.is_skip() {
                generator.kind = GeneratorKind::Sequence { start: 1, step: 1 };
            }
        }
    }
    GeneratorPlan {
        row_count,
        seed: DEFAULT_SEED,
        batch_size: DEFAULT_BATCH_SIZE,
        columns,
    }
}

/// The kinds a click on a column of the dialog may choose, in the order it cycles them.
/// `Skip` is offered only where an empty column does not break the statement.
pub fn choices_for(column: &Column) -> Vec<GeneratorKind> {
    let mut choices = Vec::new();
    if column.nullable || column.primary_key {
        choices.push(GeneratorKind::Skip);
    }
    match column.kind {
        ColumnKind::Integer => {
            choices.push(GeneratorKind::Sequence { start: 1, step: 1 });
            choices.push(GeneratorKind::IntRange { min: 1, max: 1_000 });
        }
        ColumnKind::Decimal | ColumnKind::Number => {
            choices.push(GeneratorKind::DecimalRange {
                min: 0.,
                max: 1_000.,
                scale: 2,
            });
            choices.push(GeneratorKind::Sequence { start: 1, step: 1 });
        }
        ColumnKind::Boolean => choices.push(GeneratorKind::Boolean),
        ColumnKind::Date | ColumnKind::Time | ColumnKind::Timestamp => {
            choices.push(GeneratorKind::TimestampRecent);
        }
        ColumnKind::Text | ColumnKind::Other => {
            choices.push(GeneratorKind::FullName);
            choices.push(GeneratorKind::Email);
            choices.push(GeneratorKind::City);
            choices.push(GeneratorKind::Phone);
            choices.push(GeneratorKind::Uuid);
            choices.push(GeneratorKind::EnumChoice(vec![
                "active".to_owned(),
                "pending".to_owned(),
                "closed".to_owned(),
            ]));
            choices.push(GeneratorKind::TimestampRecent);
            choices.push(GeneratorKind::TextPattern {
                prefix: format!("{}_", column.name.to_ascii_lowercase()),
            });
        }
        ColumnKind::Binary => {}
    }
    if choices.is_empty() {
        choices.push(GeneratorKind::Skip);
    }
    choices
}

/// A SplitMix64: no state besides the counter, and a seed always gives the same numbers.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    /// A number from `0` up to `bound`, never `bound` itself; zero stays zero.
    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next_u64() % bound
        }
    }

    /// Whether an event of `percent` chances in a hundred happens.
    fn chance(&mut self, percent: u8) -> bool {
        percent > 0 && self.below(100) < u64::from(percent)
    }
}

/// The seed of the column at `index`: one seed gives every column its own stream, so a
/// column keeps its values when a column before it changes.
fn column_seed(seed: u64, index: usize) -> u64 {
    seed ^ (index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// The rows of a plan: one cell per column of the plan, with the name of the column. A
/// missing value is `None`, which a statement writes as `NULL`; a column with `Skip` has
/// `None` too, and the statements leave it out.
pub fn generate_rows(plan: &GeneratorPlan) -> Vec<Vec<(String, Option<String>)>> {
    let mut rngs: Vec<Rng> = plan
        .columns
        .iter()
        .enumerate()
        .map(|(index, _)| Rng::new(column_seed(plan.seed, index)))
        .collect();
    let mut rows = Vec::with_capacity(plan.row_count);
    for row in 0..plan.row_count {
        let mut cells = Vec::with_capacity(plan.columns.len());
        for (index, column) in plan.columns.iter().enumerate() {
            let rng = &mut rngs[index];
            let value = generate_value(&column.kind, row, rng);
            let value = match value {
                Some(_)
                    if column.nullable
                        && !column.primary_key
                        && rng.chance(column.null_percent) =>
                {
                    None
                }
                other => other,
            };
            cells.push((column.column.clone(), value));
        }
        rows.push(cells);
    }
    rows
}

/// One value of a generator, or `None` for a column that is not written.
fn generate_value(kind: &GeneratorKind, row: usize, rng: &mut Rng) -> Option<String> {
    match kind {
        GeneratorKind::Skip => None,
        GeneratorKind::Sequence { start, step } => {
            let row = i64::try_from(row).unwrap_or(i64::MAX);
            Some(start.saturating_add(step.saturating_mul(row)).to_string())
        }
        GeneratorKind::IntRange { min, max } => {
            let (low, high) = if min <= max {
                (*min, *max)
            } else {
                (*max, *min)
            };
            let span = high.saturating_sub(low).saturating_add(1).max(1) as u64;
            let offset = rng.below(span) as i64;
            Some(low.saturating_add(offset).to_string())
        }
        GeneratorKind::DecimalRange { min, max, scale } => {
            let (low, high) = if min <= max {
                (*min, *max)
            } else {
                (*max, *min)
            };
            let unit = rng.next_u64() as f64 / u64::MAX as f64;
            let value = low + (high - low) * unit;
            let scale = (*scale).min(10);
            Some(format!("{value:.scale$}"))
        }
        GeneratorKind::Boolean => Some(if rng.below(2) == 1 { "true" } else { "false" }.to_owned()),
        GeneratorKind::Uuid => Some(uuid(rng)),
        GeneratorKind::FullName => {
            let first = FIRST_NAMES[rng.below(FIRST_NAMES.len() as u64) as usize];
            let last = LAST_NAMES[rng.below(LAST_NAMES.len() as u64) as usize];
            Some(format!("{first} {last}"))
        }
        GeneratorKind::Email => {
            let first = FIRST_NAMES[rng.below(FIRST_NAMES.len() as u64) as usize];
            let last = LAST_NAMES[rng.below(LAST_NAMES.len() as u64) as usize];
            let domain = DOMAINS[rng.below(DOMAINS.len() as u64) as usize];
            Some(format!(
                "{}.{}@{domain}",
                first.to_ascii_lowercase(),
                last.to_ascii_lowercase()
            ))
        }
        GeneratorKind::City => Some(CITIES[rng.below(CITIES.len() as u64) as usize].to_owned()),
        GeneratorKind::Phone => Some(format!(
            "+1-555-{:03}-{:04}",
            rng.below(1_000),
            rng.below(10_000)
        )),
        GeneratorKind::TimestampRecent => {
            let seconds = rng.below(RECENT_DAYS * 24 * 60 * 60);
            Some(timestamp_text(RECENT_DAY, seconds))
        }
        GeneratorKind::EnumChoice(values) => {
            if values.is_empty() {
                None
            } else {
                Some(values[rng.below(values.len() as u64) as usize].clone())
            }
        }
        GeneratorKind::TextPattern { prefix } => Some(format!("{prefix}{:04}", rng.below(10_000))),
    }
}

const FIRST_NAMES: [&str; 16] = [
    "Ann", "Bob", "Clara", "Dmitri", "Elena", "Farid", "Grace", "Hiro", "Ivan", "Julia", "Ken",
    "Lena", "Marco", "Nina", "Omar", "Petra",
];
const LAST_NAMES: [&str; 14] = [
    "Smith", "Ivanov", "Garcia", "Muller", "Novak", "Kim", "Rossi", "Dubois", "Silva", "Wang",
    "Kowalski", "Petrov", "Haddad", "Andersen",
];
const CITIES: [&str; 12] = [
    "Berlin",
    "London",
    "Paris",
    "Madrid",
    "Rome",
    "Prague",
    "Warsaw",
    "Vienna",
    "Amsterdam",
    "Lisbon",
    "Budapest",
    "Dublin",
];
const DOMAINS: [&str; 3] = ["example.com", "example.org", "example.net"];

/// A timestamp of `base_day` days since 1970-01-01 plus the day and the time of `seconds`,
/// as `YYYY-MM-DD HH:MM:SS`.
fn timestamp_text(base_day: i64, seconds: u64) -> String {
    let day = base_day + (seconds / 86_400) as i64;
    let time = seconds % 86_400;
    let (year, month, date) = civil_from_days(day);
    let hour = time / 3_600;
    let minute = (time % 3_600) / 60;
    let second = time % 60;
    format!("{year:04}-{month:02}-{date:02} {hour:02}:{minute:02}:{second:02}")
}

/// The year, month and day of a count of days since 1970-01-01, by the civil calendar.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let date = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, date)
}

/// A version 4 UUID of the numbers of `rng`.
fn uuid(rng: &mut Rng) -> String {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&rng.next_u64().to_le_bytes());
    bytes[8..].copy_from_slice(&rng.next_u64().to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 0x0f) as usize] as char);
    }
    text
}

/// The value of a generated text in the kind of its column, ready for `insert_literal`.
fn value_of(column: &Column, text: &str) -> Value {
    match column.kind {
        ColumnKind::Integer => text
            .parse::<i64>()
            .map(Value::Integer)
            .unwrap_or_else(|_| Value::Decimal(text.to_owned())),
        ColumnKind::Decimal | ColumnKind::Number => Value::Decimal(text.to_owned()),
        ColumnKind::Boolean => Value::Boolean(text == "true" || text == "1"),
        ColumnKind::Date => Value::Date(text.get(..10).unwrap_or(text).to_owned()),
        ColumnKind::Time => Value::Time(time_part(text)),
        ColumnKind::Timestamp => Value::Timestamp(text.to_owned()),
        ColumnKind::Binary | ColumnKind::Text | ColumnKind::Other => Value::Text(text.to_owned()),
    }
}

/// The time of a timestamp text, or the whole text when it carries no date.
fn time_part(text: &str) -> String {
    text.get(11..19).unwrap_or(text).to_owned()
}

/// The `INSERT` statements of a plan, one statement per batch of rows. A column with
/// `Skip` is left out of the column list; a missing value is `NULL`. A column that neither
/// allows `NULL` nor belongs to the key has to have a generator, and the plan fails when it
/// does not, before the database says the same.
pub fn generate_insert_batches(
    table: &Table,
    dialect: Dialect,
    plan: &GeneratorPlan,
) -> Result<Vec<String>, String> {
    if plan.row_count == 0 {
        return Err("Generate at least one row.".to_owned());
    }
    if plan.batch_size == 0 {
        return Err("The size of a batch is at least one row.".to_owned());
    }
    let mut columns: Vec<Column> = Vec::new();
    for generator in &plan.columns {
        let Some(column) = table
            .columns
            .iter()
            .find(|column| column.name == generator.column)
        else {
            return Err(format!(
                "The table has no column {} to generate.",
                generator.column
            ));
        };
        if generator.kind.is_skip() {
            if !column.nullable && !column.primary_key {
                return Err(format!(
                    "The column {} does not allow NULL: choose a generator for it.",
                    column.name
                ));
            }
            continue;
        }
        columns.push(column.clone());
    }
    if columns.is_empty() {
        return Err("Choose at least one column to generate.".to_owned());
    }

    let table_ref = TableRef::new(table.schema.clone(), table.name.clone());
    let names: Vec<String> = columns
        .iter()
        .map(|column| dialect.quote_name(&column.name))
        .collect();
    let prefix = format!(
        "INSERT INTO {} ({}) VALUES (",
        table_ref.qualified(dialect),
        names.join(", ")
    );
    let qualified = table_ref.qualified(dialect);
    let rows = generate_rows(plan);
    let mut batches = Vec::new();
    for chunk in rows.chunks(plan.batch_size) {
        let mut values = Vec::with_capacity(chunk.len());
        for cells in chunk {
            let values_of_row: Vec<Value> = columns
                .iter()
                .map(|column| {
                    let text = cells
                        .iter()
                        .find(|(name, _)| name == &column.name)
                        .and_then(|(_, value)| value.as_deref());
                    match text {
                        Some(text) => value_of(column, text),
                        None => Value::Null,
                    }
                })
                .collect();
            let statement = insert_literal(dialect, &table_ref, &columns, &values_of_row);
            let values_of_row = statement
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(')'))
                .ok_or_else(|| "A value cannot be written as a literal.".to_owned())?;
            values.push(values_of_row.to_owned());
        }
        if dialect == Dialect::Oracle {
            let mut statement = String::from("INSERT ALL\n");
            for values_of_row in &values {
                statement.push_str(&format!(
                    "  INTO {qualified} ({}) VALUES ({values_of_row})\n",
                    names.join(", ")
                ));
            }
            statement.push_str("SELECT 1 FROM DUAL;");
            batches.push(statement);
        } else {
            let body: Vec<String> = values
                .iter()
                .map(|values_of_row| format!("  ({values_of_row})"))
                .collect();
            batches.push(format!(
                "INSERT INTO {qualified} ({}) VALUES\n{};",
                names.join(", "),
                body.join(",\n")
            ));
        }
    }
    Ok(batches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::TableKind;

    fn column(name: &str, kind: ColumnKind, nullable: bool, primary_key: bool) -> Column {
        Column {
            name: name.into(),
            type_name: "T".into(),
            kind,
            nullable,
            primary_key,
        }
    }

    fn table(columns: Vec<Column>) -> Table {
        Table {
            schema: "PUBLIC".into(),
            name: "CUSTOMERS".into(),
            kind: TableKind::Table,
            columns,
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            partial: false,
        }
    }

    fn generator_of(column: Column) -> GeneratorKind {
        infer_column_generator(&column).kind
    }

    #[test]
    fn a_name_chooses_the_generator_of_a_text_column() {
        assert_eq!(
            generator_of(column("EMAIL", ColumnKind::Text, true, false)),
            GeneratorKind::Email
        );
        assert_eq!(
            generator_of(column("FULL_NAME", ColumnKind::Text, true, false)),
            GeneratorKind::FullName
        );
        assert_eq!(
            generator_of(column("CITY", ColumnKind::Text, true, false)),
            GeneratorKind::City
        );
        assert_eq!(
            generator_of(column("PHONE", ColumnKind::Text, true, false)),
            GeneratorKind::Phone
        );
        assert_eq!(
            generator_of(column("EXTERNAL_UUID", ColumnKind::Text, true, false)),
            GeneratorKind::Uuid
        );
        assert!(matches!(
            generator_of(column("STATUS", ColumnKind::Text, true, false)),
            GeneratorKind::EnumChoice(values) if !values.is_empty()
        ));
    }

    #[test]
    fn a_kind_chooses_the_generator_when_the_name_says_nothing() {
        assert_eq!(
            generator_of(column("AGE", ColumnKind::Integer, true, false)),
            GeneratorKind::IntRange { min: 1, max: 1_000 }
        );
        assert_eq!(
            generator_of(column("RATING", ColumnKind::Decimal, true, false)),
            GeneratorKind::DecimalRange {
                min: 0.,
                max: 1_000.,
                scale: 2
            }
        );
        assert_eq!(
            generator_of(column("ACTIVE", ColumnKind::Boolean, true, false)),
            GeneratorKind::Boolean
        );
        assert_eq!(
            generator_of(column("DETAILS", ColumnKind::Text, true, false)),
            GeneratorKind::TextPattern {
                prefix: "details_".to_owned()
            }
        );
        assert_eq!(
            generator_of(column("PHOTO", ColumnKind::Binary, true, false)),
            GeneratorKind::Skip
        );
    }

    #[test]
    fn an_integer_key_is_skipped_and_the_other_columns_are_filled() {
        let columns = vec![
            column("ID", ColumnKind::Integer, false, true),
            column("EMAIL", ColumnKind::Text, false, false),
            column("NOTE", ColumnKind::Text, true, false),
        ];
        let plan = default_plan(&table(columns), 25);

        assert_eq!(plan.row_count, 25);
        assert_eq!(plan.seed, DEFAULT_SEED);
        assert_eq!(plan.columns[0].kind, GeneratorKind::Skip);
        assert_eq!(plan.columns[1].kind, GeneratorKind::Email);
        assert_eq!(
            plan.columns[2].kind,
            GeneratorKind::TextPattern {
                prefix: "note_".to_owned()
            }
        );
    }

    #[test]
    fn a_key_of_two_columns_is_written_by_a_sequence() {
        let columns = vec![
            column("ORDER_ID", ColumnKind::Integer, false, true),
            column("ITEM_ID", ColumnKind::Integer, false, true),
            column("NOTE", ColumnKind::Text, true, false),
        ];
        let plan = default_plan(&table(columns), 3);

        assert_eq!(
            plan.columns[0].kind,
            GeneratorKind::Sequence { start: 1, step: 1 }
        );
        assert_eq!(
            plan.columns[1].kind,
            GeneratorKind::Sequence { start: 1, step: 1 }
        );
    }

    #[test]
    fn the_same_seed_gives_the_same_rows_and_another_seed_gives_others() {
        let table = table(vec![
            column("ID", ColumnKind::Integer, false, true),
            column("EMAIL", ColumnKind::Text, false, false),
            column("AGE", ColumnKind::Integer, true, false),
        ]);
        let plan = default_plan(&table, 20);
        let first = generate_rows(&plan);
        let second = generate_rows(&plan);
        assert_eq!(first, second, "a seed is a promise");
        assert_eq!(first.len(), 20);

        let mut other = plan.clone();
        other.seed = plan.seed.wrapping_add(1);
        assert_ne!(first, generate_rows(&other));
    }

    #[test]
    fn a_skipped_column_has_no_value_and_a_nullable_one_can_be_null() {
        let plan = GeneratorPlan {
            row_count: 40,
            seed: 7,
            batch_size: 100,
            columns: vec![
                ColumnGenerator {
                    column: "ID".into(),
                    kind: GeneratorKind::Skip,
                    null_percent: 0,
                    nullable: false,
                    primary_key: true,
                },
                ColumnGenerator {
                    column: "NOTE".into(),
                    kind: GeneratorKind::TextPattern { prefix: "n".into() },
                    null_percent: 100,
                    nullable: true,
                    primary_key: false,
                },
            ],
        };
        let rows = generate_rows(&plan);
        assert!(rows.iter().all(|row| row[0].1.is_none()));
        assert!(
            rows.iter().all(|row| row[1].1.is_none()),
            "every row is NULL"
        );
    }

    #[test]
    fn a_not_null_column_is_never_null_whatever_the_percent() {
        let plan = GeneratorPlan {
            row_count: 50,
            seed: 11,
            batch_size: 100,
            columns: vec![ColumnGenerator {
                column: "NAME".into(),
                kind: GeneratorKind::FullName,
                null_percent: 100,
                nullable: false,
                primary_key: false,
            }],
        };
        assert!(generate_rows(&plan).iter().all(|row| row[0].1.is_some()));
    }

    #[test]
    fn a_sequence_counts_from_its_start_by_its_step() {
        let plan = GeneratorPlan {
            row_count: 3,
            seed: 1,
            batch_size: 10,
            columns: vec![ColumnGenerator {
                column: "ID".into(),
                kind: GeneratorKind::Sequence {
                    start: 100,
                    step: 5,
                },
                null_percent: 0,
                nullable: false,
                primary_key: true,
            }],
        };
        let rows = generate_rows(&plan);
        let values: Vec<&str> = rows
            .iter()
            .map(|row| row[0].1.as_deref().expect("a value"))
            .collect();
        assert_eq!(values, ["100", "105", "110"]);
    }

    #[test]
    fn a_recent_timestamp_reads_as_a_date_and_a_time() {
        let plan = GeneratorPlan {
            row_count: 10,
            seed: 3,
            batch_size: 10,
            columns: vec![ColumnGenerator {
                column: "CREATED".into(),
                kind: GeneratorKind::TimestampRecent,
                null_percent: 0,
                nullable: false,
                primary_key: false,
            }],
        };
        for row in generate_rows(&plan) {
            let text = row[0].1.as_deref().expect("a value");
            assert_eq!(text.len(), 19, "{text}");
            assert!(text.starts_with("20"), "{text}");
            assert_eq!(&text[10..11], " ");
        }
    }

    #[test]
    fn a_uuid_has_sixteen_bytes_and_the_version_four_mark() {
        let plan = GeneratorPlan {
            row_count: 5,
            seed: 9,
            batch_size: 10,
            columns: vec![ColumnGenerator {
                column: "TOKEN".into(),
                kind: GeneratorKind::Uuid,
                null_percent: 0,
                nullable: false,
                primary_key: false,
            }],
        };
        for row in generate_rows(&plan) {
            let text = row[0].1.as_deref().expect("a value");
            assert_eq!(text.len(), 36, "{text}");
            assert_eq!(text.as_bytes()[14], b'4', "{text}");
            assert!(
                matches!(text.as_bytes()[19], b'8' | b'9' | b'a' | b'b'),
                "{text}"
            );
        }
    }

    #[test]
    fn the_batch_of_a_postgresql_table_quotes_its_names_and_its_text() {
        let table = table(vec![
            column("ID", ColumnKind::Integer, false, true),
            column("NAME", ColumnKind::Text, false, false),
            column("NOTE", ColumnKind::Text, true, false),
        ]);
        let plan = GeneratorPlan {
            row_count: 2,
            seed: 1,
            batch_size: 100,
            columns: vec![
                ColumnGenerator {
                    column: "ID".into(),
                    kind: GeneratorKind::Skip,
                    null_percent: 0,
                    nullable: false,
                    primary_key: true,
                },
                ColumnGenerator {
                    column: "NAME".into(),
                    kind: GeneratorKind::EnumChoice(vec!["Ann O'Neil".to_owned()]),
                    null_percent: 0,
                    nullable: false,
                    primary_key: false,
                },
                ColumnGenerator {
                    column: "NOTE".into(),
                    kind: GeneratorKind::TextPattern {
                        prefix: "it's ".to_owned(),
                    },
                    null_percent: 100,
                    nullable: true,
                    primary_key: false,
                },
            ],
        };
        let batches = generate_insert_batches(&table, Dialect::PostgreSql, &plan).unwrap();

        assert_eq!(batches.len(), 1);
        assert!(batches[0].starts_with(
            "INSERT INTO \"PUBLIC\".\"CUSTOMERS\" (\"NAME\", \"NOTE\") VALUES\n  ('Ann O''Neil', NULL)"
        ), "{}", batches[0]);
        assert!(
            !batches[0].contains("\"ID\""),
            "a skipped key is not written"
        );
    }

    #[test]
    fn the_batches_of_mysql_and_h2_follow_their_own_quoting() {
        let table = table(vec![
            column("ID", ColumnKind::Integer, false, true),
            column("NOTE", ColumnKind::Text, true, false),
        ]);
        let plan = GeneratorPlan {
            row_count: 2,
            seed: 1,
            batch_size: 1,
            columns: vec![
                ColumnGenerator {
                    column: "ID".into(),
                    kind: GeneratorKind::Sequence { start: 1, step: 1 },
                    null_percent: 0,
                    nullable: false,
                    primary_key: true,
                },
                ColumnGenerator {
                    column: "NOTE".into(),
                    kind: GeneratorKind::TextPattern {
                        prefix: "a\\b".to_owned(),
                    },
                    null_percent: 0,
                    nullable: true,
                    primary_key: false,
                },
            ],
        };
        let my_sql = generate_insert_batches(&table, Dialect::MySql, &plan).unwrap();
        assert_eq!(my_sql.len(), 2, "one row per batch");
        assert!(
            my_sql[0].starts_with(
                "INSERT INTO `PUBLIC`.`CUSTOMERS` (`ID`, `NOTE`) VALUES\n  (1, 'a\\\\b"
            ),
            "{}",
            my_sql[0]
        );

        let h2 = generate_insert_batches(&table, Dialect::H2, &plan).unwrap();
        assert!(
            h2[0].starts_with("INSERT INTO \"PUBLIC\".\"CUSTOMERS\" (\"ID\", \"NOTE\") VALUES"),
            "{}",
            h2[0]
        );
        assert!(h2[0].contains("'a\\b"), "{}", h2[0]);
        assert!(h2[1].contains("(2, 'a\\b"), "{}", h2[1]);
    }

    #[test]
    fn a_batch_of_postgresql_holds_the_rows_it_is_asked_for() {
        let table = table(vec![column("AGE", ColumnKind::Integer, true, false)]);
        let plan = default_plan(&table, 250);
        let batches = generate_insert_batches(&table, Dialect::PostgreSql, &plan).unwrap();

        assert_eq!(batches.len(), 3, "100, 100, 50 rows");
        assert_eq!(batches[0].matches("  (").count(), 100);
        assert_eq!(batches[2].matches("  (").count(), 50);
    }

    #[test]
    fn a_plan_without_rows_or_columns_says_why_it_fails() {
        let table = table(vec![column("AGE", ColumnKind::Integer, true, false)]);
        let mut plan = default_plan(&table, 0);
        assert_eq!(
            generate_insert_batches(&table, Dialect::H2, &plan).unwrap_err(),
            "Generate at least one row."
        );

        plan.row_count = 5;
        plan.columns[0].kind = GeneratorKind::Skip;
        assert_eq!(
            generate_insert_batches(&table, Dialect::H2, &plan).unwrap_err(),
            "Choose at least one column to generate."
        );
    }

    #[test]
    fn a_not_null_column_without_a_generator_is_refused() {
        let table = table(vec![
            column("ID", ColumnKind::Integer, false, true),
            column("NAME", ColumnKind::Text, false, false),
        ]);
        let mut plan = default_plan(&table, 5);
        plan.columns[1].kind = GeneratorKind::Skip;

        assert_eq!(
            generate_insert_batches(&table, Dialect::H2, &plan).unwrap_err(),
            "The column NAME does not allow NULL: choose a generator for it."
        );
    }

    #[test]
    fn the_choices_of_a_text_column_start_with_skip_and_cycle_the_rest() {
        let choices = choices_for(&column("NAME", ColumnKind::Text, true, false));
        assert_eq!(choices[0], GeneratorKind::Skip);
        assert!(choices.contains(&GeneratorKind::Email));
        assert!(
            !choices_for(&column("NAME", ColumnKind::Text, false, false))
                .contains(&GeneratorKind::Skip)
        );

        let choices = choices_for(&column("ID", ColumnKind::Integer, false, true));
        assert_eq!(choices[0], GeneratorKind::Skip);
        assert_eq!(choices[1], GeneratorKind::Sequence { start: 1, step: 1 });
    }

    #[test]
    fn a_table_without_columns_has_nothing_to_generate() {
        let plan = default_plan(&table(Vec::new()), 10);
        assert!(plan.columns.is_empty());
        assert_eq!(
            generate_insert_batches(&table(Vec::new()), Dialect::H2, &plan).unwrap_err(),
            "Choose at least one column to generate."
        );
    }
}
