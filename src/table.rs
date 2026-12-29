use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ValueType {
    Text = 0x01,
    Int64 = 0x02,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Int64(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Record {
    columns: Vec<String>,
    values: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub value_type: ValueType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableDef {
    name: String,
    columns: Vec<Column>,
    primary_key_column_count: usize,
    prefix: u32,
    indexes: Vec<IndexDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexId {
    PrimaryKey,
    Secondary(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Infinity {
    Negative,
    Positive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct IndexDef {
    column_names: Vec<String>,
    prefix: u32,
}

impl Value {
    pub fn value_type(&self) -> ValueType {
        match self {
            Value::Text(_) => ValueType::Text,
            Value::Int64(_) => ValueType::Int64,
        }
    }
}

impl Record {
    pub fn new() -> Record {
        Record::default()
    }

    pub fn add_text(self, column: &str, text: &str) -> Record {
        self.add_value(column, Value::Text(text.to_string()))
    }

    pub fn add_int64(self, column: &str, int64: i64) -> Record {
        self.add_value(column, Value::Int64(int64))
    }

    pub fn column_names(&self) -> &[String] {
        &self.columns
    }

    pub fn get(&self, column: &str) -> Option<&Value> {
        let index = self.columns.iter().position(|name| name == column)?;

        Some(&self.values[index])
    }

    pub fn add_value(mut self, column: &str, value: Value) -> Record {
        self.columns.push(column.to_string());
        self.values.push(value);
        self
    }
}

impl Column {
    pub fn new(name: &str, value_type: ValueType) -> Column {
        Column {
            name: name.to_string(),
            value_type,
        }
    }
}

impl TableDef {
    pub fn new(
        name: &str,
        columns: Vec<Column>,
        primary_key_column_count: usize,
    ) -> Result<TableDef> {
        if primary_key_column_count == 0 || primary_key_column_count > columns.len() {
            return Err(Error::InvalidSchema(format!(
                "primary key must cover 1 to {} columns",
                columns.len()
            )));
        }

        if let Some(duplicate) = find_duplicate_column(columns.iter().map(|column| &column.name)) {
            return Err(Error::InvalidSchema(format!(
                "duplicate column {duplicate}"
            )));
        }

        Ok(TableDef {
            name: name.to_string(),
            columns,
            primary_key_column_count,
            prefix: 0,
            indexes: Vec::new(),
        })
    }

    pub fn add_index(mut self, column_names: &[&str]) -> Result<TableDef> {
        if column_names.is_empty() {
            return Err(Error::InvalidSchema(
                "index must cover at least one column".to_string(),
            ));
        }

        let column_names: Vec<String> = column_names.iter().map(|name| name.to_string()).collect();

        if let Some(unknown) = column_names
            .iter()
            .find(|name| self.find_column_position(name).is_none())
        {
            return Err(Error::InvalidSchema(format!("unknown column {unknown}")));
        }

        if let Some(duplicate) = find_duplicate_column(column_names.iter()) {
            return Err(Error::InvalidSchema(format!(
                "duplicate column {duplicate} in index"
            )));
        }

        if self
            .indexes
            .iter()
            .any(|index| index.column_names == column_names)
        {
            return Err(Error::InvalidSchema(format!(
                "index on ({}) already exists",
                column_names.join(", ")
            )));
        }

        self.indexes.push(IndexDef {
            column_names,
            prefix: 0,
        });
        Ok(self)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn column_names(&self) -> Vec<&str> {
        self.columns
            .iter()
            .map(|column| column.name.as_str())
            .collect()
    }

    pub fn primary_key_column_names(&self) -> Vec<&str> {
        self.primary_key_columns()
            .iter()
            .map(|column| column.name.as_str())
            .collect()
    }

    pub fn prefix(&self) -> u32 {
        self.prefix
    }

    pub(crate) fn with_prefix(mut self, prefix: u32) -> TableDef {
        self.prefix = prefix;

        for (index, index_prefix) in self.indexes.iter_mut().zip(prefix + 1..) {
            index.prefix = index_prefix;
        }

        self
    }

    pub(crate) fn add_prefixed_index(self, column_names: &[&str], prefix: u32) -> Result<TableDef> {
        let mut table_def = self.add_index(column_names)?;

        if let Some(index) = table_def.indexes.last_mut() {
            index.prefix = prefix;
        }

        Ok(table_def)
    }

    pub(crate) fn index_ids(&self) -> impl DoubleEndedIterator<Item = IndexId> {
        std::iter::once(IndexId::PrimaryKey).chain((0..self.indexes.len()).map(IndexId::Secondary))
    }

    pub(crate) fn count_indexes(&self) -> usize {
        self.indexes.len()
    }

    pub(crate) fn count_prefixes(&self) -> u32 {
        1 + self.indexes.len() as u32
    }

    pub fn extract_primary_key_values(&self, record: &Record) -> Result<Vec<Value>> {
        order_values(record, self.primary_key_columns())
    }

    pub fn extract_row_values(&self, record: &Record) -> Result<Vec<Value>> {
        order_values(record, &self.columns)
    }

    pub fn encode_row(&self, row_values: &[Value]) -> (Vec<u8>, Vec<u8>) {
        let (primary_key_values, values) = row_values.split_at(self.primary_key_column_count);

        (
            self.encode_key(primary_key_values),
            self.encode_values(values),
        )
    }

    pub fn decode_row(&self, primary_key_values: Vec<Value>, encoded: &[u8]) -> Result<Record> {
        let values = primary_key_values
            .into_iter()
            .chain(self.decode_values(encoded)?);
        let columns = self.columns.iter().map(|column| column.name.clone());

        Ok(Record {
            columns: columns.collect(),
            values: values.collect(),
        })
    }

    pub fn encode_key(&self, primary_key_values: &[Value]) -> Vec<u8> {
        let mut key = self.encode_start_key();

        key.extend(self.encode_values(primary_key_values));
        key
    }

    pub fn encode_start_key(&self) -> Vec<u8> {
        self.encode_index_start_key(IndexId::PrimaryKey)
    }

    pub fn encode_end_key(&self) -> Vec<u8> {
        self.encode_index_end_key(IndexId::PrimaryKey)
    }

    pub fn is_key_in_table(&self, key: &[u8]) -> bool {
        self.is_key_in_index(IndexId::PrimaryKey, key)
    }

    pub fn find_index(&self, bound_records: &[&Record]) -> Option<IndexId> {
        if bound_records
            .iter()
            .any(|record| record.column_names().is_empty())
        {
            return None;
        }

        let secondary_indexes = (0..self.indexes.len()).map(IndexId::Secondary);

        std::iter::once(IndexId::PrimaryKey)
            .chain(secondary_indexes)
            .find(|&index| {
                let index_column_names = self.build_index_column_names(index);

                bound_records
                    .iter()
                    .all(|record| is_leading_column_set(&index_column_names, record))
            })
    }

    pub fn encode_index_start_key(&self, index: IndexId) -> Vec<u8> {
        self.index_prefix(index).to_be_bytes().to_vec()
    }

    pub fn encode_index_end_key(&self, index: IndexId) -> Vec<u8> {
        let next_prefix = self
            .index_prefix(index)
            .checked_add(1)
            .expect("table prefixes stay below u32::MAX");

        next_prefix.to_be_bytes().to_vec()
    }

    pub fn is_key_in_index(&self, index: IndexId, key: &[u8]) -> bool {
        key.starts_with(&self.encode_index_start_key(index))
    }

    pub fn encode_index_bound(
        &self,
        index: IndexId,
        record: &Record,
        infinity: Infinity,
    ) -> Result<Vec<u8>> {
        let index_column_names = self.build_index_column_names(index);
        let leading_column_count = record.column_names().len().min(index_column_names.len());
        let leading_columns: Vec<Column> = index_column_names[..leading_column_count]
            .iter()
            .map(|name| self.columns[self.load_column_position(name)].clone())
            .collect();

        let mut key = self.encode_index_start_key(index);

        key.extend(self.encode_values(&order_values(record, &leading_columns)?));

        if infinity == Infinity::Positive {
            key.push(POSITIVE_INFINITY);
        }

        Ok(key)
    }

    pub fn decode_index_key(&self, index: IndexId, key: &[u8]) -> Result<Vec<Value>> {
        let (prefix_bytes, encoded) = key.split_first_chunk::<4>().ok_or(Error::Corrupt)?;

        if u32::from_be_bytes(*prefix_bytes) != self.index_prefix(index) {
            return Err(Error::Corrupt);
        }

        let IndexId::Secondary(position) = index else {
            return decode_column_values(encoded, self.primary_key_columns());
        };

        let index_key_positions = self.build_index_key_positions(&self.indexes[position]);
        let index_key_columns: Vec<Column> = index_key_positions
            .iter()
            .map(|&column_position| self.columns[column_position].clone())
            .collect();
        let index_key_values = decode_column_values(encoded, &index_key_columns)?;

        Ok((0..self.primary_key_column_count)
            .map(|primary_key_position| {
                let value_position = index_key_positions
                    .iter()
                    .position(|&column_position| column_position == primary_key_position)
                    .expect("index keys end with the primary key");

                index_key_values[value_position].clone()
            })
            .collect())
    }

    pub fn decode_key(&self, key: &[u8]) -> Result<Vec<Value>> {
        self.decode_index_key(IndexId::PrimaryKey, key)
    }

    pub fn encode_index_keys(&self, row_values: &[Value]) -> Vec<Vec<u8>> {
        (0..self.indexes.len())
            .map(|position| self.encode_secondary_index_key(position, row_values))
            .collect()
    }

    pub(crate) fn encode_secondary_index_key(
        &self,
        position: usize,
        row_values: &[Value],
    ) -> Vec<u8> {
        let index = &self.indexes[position];
        let mut key = index.prefix.to_be_bytes().to_vec();

        for column_position in self.build_index_key_positions(index) {
            key.extend(encode_value(&row_values[column_position]));
        }

        key
    }

    pub fn decode_row_values(&self, key: &[u8], encoded: &[u8]) -> Result<Vec<Value>> {
        let mut row_values = self.decode_key(key)?;

        row_values.extend(self.decode_values(encoded)?);
        Ok(row_values)
    }

    pub fn encode_values(&self, values: &[Value]) -> Vec<u8> {
        values.iter().flat_map(encode_value).collect()
    }

    pub fn decode_values(&self, encoded: &[u8]) -> Result<Vec<Value>> {
        decode_column_values(encoded, self.value_columns())
    }

    fn primary_key_columns(&self) -> &[Column] {
        &self.columns[..self.primary_key_column_count]
    }

    fn value_columns(&self) -> &[Column] {
        &self.columns[self.primary_key_column_count..]
    }

    fn index_prefix(&self, index: IndexId) -> u32 {
        match index {
            IndexId::PrimaryKey => self.prefix,
            IndexId::Secondary(position) => self.indexes[position].prefix,
        }
    }

    pub(crate) fn build_index_column_names(&self, index: IndexId) -> Vec<&str> {
        match index {
            IndexId::PrimaryKey => self
                .primary_key_columns()
                .iter()
                .map(|column| column.name.as_str())
                .collect(),
            IndexId::Secondary(position) => self.indexes[position]
                .column_names
                .iter()
                .map(String::as_str)
                .collect(),
        }
    }

    fn load_column_position(&self, name: &str) -> usize {
        self.find_column_position(name)
            .expect("index columns exist in the table")
    }

    pub(crate) fn find_value_type(&self, name: &str) -> Option<ValueType> {
        self.find_column_position(name)
            .map(|position| self.columns[position].value_type)
    }

    fn find_column_position(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column.name == name)
    }

    fn build_index_key_positions(&self, index: &IndexDef) -> Vec<usize> {
        let indexed_positions = index
            .column_names
            .iter()
            .map(|name| self.load_column_position(name));
        let remaining_primary_key_positions = (0..self.primary_key_column_count)
            .filter(|&position| !index.column_names.contains(&self.columns[position].name));

        indexed_positions
            .chain(remaining_primary_key_positions)
            .collect()
    }
}

fn order_values(record: &Record, columns: &[Column]) -> Result<Vec<Value>> {
    if let Some(duplicate) = find_duplicate_column(record.columns.iter()) {
        return Err(Error::DuplicateColumn(duplicate.clone()));
    }

    if let Some(extra) = record
        .columns
        .iter()
        .find(|name| !columns.iter().any(|column| &column.name == *name))
    {
        return Err(Error::ExtraColumn(extra.clone()));
    }

    columns
        .iter()
        .map(|column| {
            let value = record
                .get(&column.name)
                .ok_or_else(|| Error::MissingColumn(column.name.clone()))?;

            if value.value_type() != column.value_type {
                return Err(Error::WrongType(column.name.clone()));
            }

            Ok(value.clone())
        })
        .collect()
}

fn is_leading_column_set(index_column_names: &[&str], record: &Record) -> bool {
    let record_column_names = record.column_names();

    record_column_names.len() <= index_column_names.len()
        && index_column_names[..record_column_names.len()]
            .iter()
            .all(|name| {
                record_column_names
                    .iter()
                    .any(|record_column_name| record_column_name == name)
            })
}

fn find_duplicate_column<'a>(column_names: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    let mut seen = Vec::new();

    for column_name in column_names {
        if seen.contains(&column_name) {
            return Some(column_name);
        }

        seen.push(column_name);
    }

    None
}

fn decode_column_values(mut encoded: &[u8], columns: &[Column]) -> Result<Vec<Value>> {
    let mut values = Vec::with_capacity(columns.len());

    for column in columns {
        let (value, rest) = decode_value(encoded, column.value_type)?;

        values.push(value);
        encoded = rest;
    }

    if !encoded.is_empty() {
        return Err(Error::Corrupt);
    }

    Ok(values)
}

const TEXT_END: u8 = 0x00;
const TEXT_ESCAPE: u8 = 0x01;
const ESCAPED_END: [u8; 2] = [TEXT_ESCAPE, 0x01];
const ESCAPED_ESCAPE: [u8; 2] = [TEXT_ESCAPE, 0x02];
const INT64_SIGN_BIT: u64 = 1 << 63;
const POSITIVE_INFINITY: u8 = 0xff;

fn encode_value(value: &Value) -> Vec<u8> {
    let mut encoded_value = vec![value.value_type() as u8];

    match value {
        Value::Text(text) => {
            for byte in text.bytes() {
                match byte {
                    TEXT_END => encoded_value.extend_from_slice(&ESCAPED_END),
                    TEXT_ESCAPE => encoded_value.extend_from_slice(&ESCAPED_ESCAPE),
                    _ => encoded_value.push(byte),
                }
            }

            encoded_value.push(TEXT_END);
        }

        Value::Int64(int64) => {
            let flipped = int64.cast_unsigned() ^ INT64_SIGN_BIT;

            encoded_value.extend_from_slice(&flipped.to_be_bytes());
        }
    }

    encoded_value
}

fn decode_value(encoded: &[u8], value_type: ValueType) -> Result<(Value, &[u8])> {
    let (&tag, encoded) = encoded.split_first().ok_or(Error::Corrupt)?;

    if tag != value_type as u8 {
        return Err(Error::Corrupt);
    }

    match value_type {
        ValueType::Text => {
            let mut bytes = Vec::new();
            let mut rest = encoded;

            loop {
                let (&byte, after_byte) = rest.split_first().ok_or(Error::Corrupt)?;

                match byte {
                    TEXT_END => {
                        let text = String::from_utf8(bytes).map_err(|_| Error::Corrupt)?;

                        return Ok((Value::Text(text), after_byte));
                    }

                    TEXT_ESCAPE => {
                        let escape = rest.first_chunk::<2>().ok_or(Error::Corrupt)?;

                        match *escape {
                            ESCAPED_END => bytes.push(TEXT_END),
                            ESCAPED_ESCAPE => bytes.push(TEXT_ESCAPE),
                            _ => return Err(Error::Corrupt),
                        }

                        rest = &rest[2..];
                    }

                    _ => {
                        bytes.push(byte);
                        rest = after_byte;
                    }
                }
            }
        }

        ValueType::Int64 => {
            let (int64_bytes, rest) = encoded.split_first_chunk::<8>().ok_or(Error::Corrupt)?;
            let flipped = u64::from_be_bytes(*int64_bytes) ^ INT64_SIGN_BIT;

            Ok((Value::Int64(flipped.cast_signed()), rest))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_index_should_reject_empty_index() {
        let added = build_table().add_index(&[]);

        assert!(matches!(added, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn add_index_should_reject_unknown_column() {
        let added = build_table().add_index(&["unknown_field"]);

        assert!(matches!(added, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn add_index_should_reject_duplicate_column() {
        let added = build_table().add_index(&["field_text", "field_text"]);

        assert!(matches!(added, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn add_index_should_reject_existing_index() {
        let table = build_table().add_index(&["field_text"]).unwrap();

        let added = table.add_index(&["field_text"]);

        assert!(matches!(added, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn add_index_should_accept_index_with_same_columns_in_other_order() {
        let table = build_table()
            .add_index(&["field_text", "field_int64"])
            .unwrap();

        let added = table.add_index(&["field_int64", "field_text"]);

        assert!(added.is_ok());
    }

    #[test]
    fn add_prefixed_index_should_give_index_its_prefix() {
        let table = build_table()
            .add_prefixed_index(&["field_text"], 200)
            .unwrap();

        let index_keys = table.encode_index_keys(&build_row_values());

        assert_eq!(index_keys[0][..4], 200u32.to_be_bytes());
    }

    #[test]
    fn add_prefixed_index_should_keep_prefixes_of_other_indexes() {
        let table = build_table()
            .add_index(&["field_text"])
            .unwrap()
            .with_prefix(100)
            .add_prefixed_index(&["field_int64"], 200)
            .unwrap();

        let index_keys = table.encode_index_keys(&build_row_values());

        assert_eq!(index_keys[0][..4], 101u32.to_be_bytes());
    }

    #[test]
    fn count_prefixes_should_count_table_alone() {
        assert_eq!(build_table().count_prefixes(), 1);
    }

    #[test]
    fn count_prefixes_should_count_table_and_indexes() {
        let table = build_table()
            .add_index(&["field_text"])
            .unwrap()
            .add_index(&["field_int64"])
            .unwrap();

        assert_eq!(table.count_prefixes(), 3);
    }

    #[test]
    fn decode_index_key_should_reject_other_prefix() {
        let table = build_indexed_table();
        let mut index_key = table.encode_index_keys(&build_row_values()).remove(0);
        index_key[3] += 1;

        assert!(matches!(
            table.decode_index_key(IndexId::Secondary(0), &index_key),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn decode_index_key_should_read_primary_key_of_secondary_index() {
        let table = build_indexed_table();
        let index_key = table.encode_index_keys(&build_row_values()).remove(0);

        let primary_key_values = table
            .decode_index_key(IndexId::Secondary(0), &index_key)
            .unwrap();

        assert_eq!(primary_key_values, [build_text("a"), build_int64(1)]);
    }

    #[test]
    fn decode_index_key_should_reorder_primary_key_columns_in_index() {
        let table = build_table()
            .add_index(&["field_int64", "pk_int64"])
            .unwrap()
            .with_prefix(100);
        let index_key = table.encode_index_keys(&build_row_values()).remove(0);

        let primary_key_values = table
            .decode_index_key(IndexId::Secondary(0), &index_key)
            .unwrap();

        assert_eq!(primary_key_values, [build_text("a"), build_int64(1)]);
    }

    #[test]
    fn decode_key_should_reject_other_prefix() {
        let table = build_table();
        let mut key = table.encode_key(&[build_text("a"), build_int64(1)]);
        key[0] = 0xff;

        assert!(matches!(table.decode_key(&key), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_key_should_reject_truncated_prefix() {
        let table = build_table();

        assert!(matches!(
            table.decode_key(&[0x01, 0x02]),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn decode_key_should_read_primary_key_values() {
        let table = build_table();
        let primary_key_values = vec![build_text("a"), build_int64(1)];

        let decoded = table
            .decode_key(&table.encode_key(&primary_key_values))
            .unwrap();

        assert_eq!(decoded, primary_key_values);
    }

    #[test]
    fn decode_row_should_return_record_in_schema_order() {
        let table = build_table();
        let (_, encoded) = table.encode_row(&[
            build_text("a"),
            build_int64(1),
            build_text("x"),
            build_int64(9),
        ]);

        let record = table
            .decode_row(vec![build_text("a"), build_int64(1)], &encoded)
            .unwrap();

        assert_eq!(
            record,
            Record::new()
                .add_text("pk_text", "a")
                .add_int64("pk_int64", 1)
                .add_text("field_text", "x")
                .add_int64("field_int64", 9)
        );
    }

    #[test]
    fn decode_row_values_should_reject_other_prefix() {
        let table = build_table();
        let (mut key, encoded) = table.encode_row(&build_row_values());
        key[0] = 0xff;

        assert!(matches!(
            table.decode_row_values(&key, &encoded),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn decode_row_values_should_read_values_in_schema_order() {
        let table = build_table();
        let (key, encoded) = table.encode_row(&build_row_values());

        let row_values = table.decode_row_values(&key, &encoded).unwrap();

        assert_eq!(row_values, build_row_values());
    }

    #[test]
    fn decode_values_should_reject_missing_tag() {
        let table = build_table();

        assert!(matches!(table.decode_values(&[]), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_wrong_tag() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_text("x"), build_int64(1)]);
        encoded[0] = ValueType::Int64 as u8;

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_text_without_end() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_text("hello"), build_int64(1)]);
        encoded.truncate(4);

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_truncated_escape() {
        let table = build_table();

        assert!(matches!(
            table.decode_values(&[ValueType::Text as u8, TEXT_ESCAPE]),
            Err(Error::Corrupt)
        ));
    }

    #[test]
    fn decode_values_should_reject_unknown_escape() {
        let table = build_table();
        let mut encoded = vec![ValueType::Text as u8, TEXT_ESCAPE, 0x03, TEXT_END];
        encoded.extend(table.encode_values(&[build_int64(1)]));

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_invalid_utf8() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_text("x"), build_int64(1)]);

        encoded[1] = 0xff;

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_truncated_int64() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_text("hello"), build_int64(1)]);
        encoded.pop();

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_trailing_bytes() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_text("hello"), build_int64(1)]);
        encoded.push(0);

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_read_encoded_values() {
        let table = build_table();
        let values = vec![build_text("hello"), build_int64(-5)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_empty_text() {
        let table = build_table();
        let values = vec![build_text(""), build_int64(0)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_escaped_text() {
        let table = build_table();
        let values = vec![build_text("\u{0}\u{1}\u{2}"), build_int64(0)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_accented_text() {
        let table = build_table();
        let values = vec![build_text("josé"), build_int64(0)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_min_int64() {
        let table = build_table();
        let values = vec![build_text("x"), build_int64(i64::MIN)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_max_int64() {
        let table = build_table();
        let values = vec![build_text("x"), build_int64(i64::MAX)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn encode_end_key_should_sort_after_every_key_of_table() {
        let table = build_table();
        let largest_key =
            table.encode_key(&[build_text(&"\u{10ffff}".repeat(100)), build_int64(i64::MAX)]);

        assert!(largest_key < table.encode_end_key());
    }

    #[test]
    fn encode_end_key_should_sort_before_keys_of_next_table() {
        let table = build_table();
        let next_table = build_table().with_prefix(table.prefix() + 1);
        let smallest_next_key = next_table.encode_key(&[build_text(""), build_int64(i64::MIN)]);

        assert!(table.encode_end_key() <= smallest_next_key);
    }

    #[test]
    fn encode_index_bound_should_reject_wrong_type() {
        let table = build_indexed_table();
        let record = Record::new().add_int64("field_text", 1);

        assert!(matches!(
            table.encode_index_bound(IndexId::Secondary(0), &record, Infinity::Negative),
            Err(Error::WrongType(column)) if column == "field_text"
        ));
    }

    #[test]
    fn encode_index_bound_should_add_nothing_for_negative_infinity() {
        let table = build_indexed_table();
        let record = Record::new().add_text("field_text", "x");

        let key = table
            .encode_index_bound(IndexId::Secondary(0), &record, Infinity::Negative)
            .unwrap();

        assert_eq!(key, [0, 0, 0, 101, 0x01, b'x', 0x00]);
    }

    #[test]
    fn encode_index_bound_should_append_ff_for_positive_infinity() {
        let table = build_indexed_table();
        let record = Record::new().add_text("field_text", "x");

        let key = table
            .encode_index_bound(IndexId::Secondary(0), &record, Infinity::Positive)
            .unwrap();

        assert_eq!(key, [0, 0, 0, 101, 0x01, b'x', 0x00, 0xff]);
    }

    #[test]
    fn encode_index_bound_should_sort_negative_infinity_before_index_keys() {
        let table = build_indexed_table();
        let record = Record::new().add_text("field_text", "x");
        let index_key = table.encode_index_keys(&build_row_values()).remove(0);

        let bound = table
            .encode_index_bound(IndexId::Secondary(0), &record, Infinity::Negative)
            .unwrap();

        assert!(bound < index_key);
    }

    #[test]
    fn encode_index_bound_should_sort_positive_infinity_after_index_keys() {
        let table = build_indexed_table();
        let record = Record::new().add_text("field_text", "x");
        let index_key = table.encode_index_keys(&build_row_values()).remove(0);

        let bound = table
            .encode_index_bound(IndexId::Secondary(0), &record, Infinity::Positive)
            .unwrap();

        assert!(bound > index_key);
    }

    #[test]
    fn encode_index_bound_should_encode_partial_primary_key() {
        let table = build_table();
        let record = Record::new().add_text("pk_text", "a");

        let key = table
            .encode_index_bound(IndexId::PrimaryKey, &record, Infinity::Negative)
            .unwrap();

        assert_eq!(key[4..], table.encode_values(&[build_text("a")]));
    }

    #[test]
    fn encode_index_keys_should_return_nothing_without_indexes() {
        let table = build_table();

        assert!(table.encode_index_keys(&build_row_values()).is_empty());
    }

    #[test]
    fn encode_index_keys_should_start_with_index_prefix() {
        let table = build_table()
            .add_index(&["field_text"])
            .unwrap()
            .with_prefix(100);

        let keys = table.encode_index_keys(&build_row_values());

        assert_eq!(keys[0][..4], 101u32.to_be_bytes());
    }

    #[test]
    fn encode_index_keys_should_append_primary_key_after_indexed_columns() {
        let table = build_table().add_index(&["field_text"]).unwrap();

        let keys = table.encode_index_keys(&build_row_values());

        assert_eq!(
            keys[0][4..],
            table.encode_values(&[build_text("x"), build_text("a"), build_int64(1)])
        );
    }

    #[test]
    fn encode_index_keys_should_skip_primary_key_columns_in_index() {
        let table = build_table()
            .add_index(&["field_int64", "pk_int64"])
            .unwrap();

        let keys = table.encode_index_keys(&build_row_values());

        assert_eq!(
            keys[0][4..],
            table.encode_values(&[build_int64(9), build_int64(1), build_text("a")])
        );
    }

    #[test]
    fn encode_index_keys_should_return_one_key_per_index() {
        let table = build_table()
            .add_index(&["field_text"])
            .unwrap()
            .add_index(&["field_int64"])
            .unwrap()
            .with_prefix(100);

        let keys = table.encode_index_keys(&build_row_values());

        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0][..4], 101u32.to_be_bytes());
        assert_eq!(keys[1][..4], 102u32.to_be_bytes());
    }

    #[test]
    fn encode_key_should_start_with_big_endian_prefix() {
        let table = build_table();

        let key = table.encode_key(&[build_text("a"), build_int64(1)]);

        assert_eq!(key[..4], [0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn encode_key_should_append_primary_key_values_after_prefix() {
        let table = build_table();

        let key = table.encode_key(&[build_text("ab"), build_int64(1)]);

        assert_eq!(
            key[4..],
            [0x01, b'a', b'b', 0x00, 0x02, 0x80, 0, 0, 0, 0, 0, 0, 1]
        );
    }

    #[test]
    fn encode_key_should_order_int64_by_value() {
        let table = build_table();
        let int64_values = [i64::MIN, -256, -1, 0, 1, 256, i64::MAX];

        let keys: Vec<Vec<u8>> = int64_values
            .iter()
            .map(|&int64| table.encode_key(&[build_text("a"), build_int64(int64)]))
            .collect();

        assert!(keys.is_sorted());
    }

    #[test]
    fn encode_key_should_order_shorter_text_first() {
        let table = build_table();

        let shorter = table.encode_key(&[build_text("a"), build_int64(9)]);
        let longer = table.encode_key(&[build_text("ab"), build_int64(1)]);

        assert!(shorter < longer);
    }

    #[test]
    fn encode_key_should_order_text_by_content_before_length() {
        let table = build_table();

        let shorter = table.encode_key(&[build_text("b"), build_int64(1)]);
        let longer = table.encode_key(&[build_text("aa"), build_int64(1)]);

        assert!(longer < shorter);
    }

    #[test]
    fn encode_key_should_order_escaped_text_by_value() {
        let table = build_table();
        let texts = ["\u{0}", "\u{0}\u{0}", "\u{1}", "\u{2}"];

        let keys: Vec<Vec<u8>> = texts
            .iter()
            .map(|text| table.encode_key(&[build_text(text), build_int64(1)]))
            .collect();

        assert!(keys.is_sorted());
    }

    #[test]
    fn encode_row_should_put_primary_key_in_key() {
        let table = build_table();
        let row_values = [
            build_text("a"),
            build_int64(1),
            build_text("x"),
            build_int64(9),
        ];

        let (key, encoded) = table.encode_row(&row_values);

        assert_eq!(key, table.encode_key(&row_values[..2]));
        assert_eq!(encoded, table.encode_values(&row_values[2..]));
    }

    #[test]
    fn encode_start_key_should_sort_before_every_key_of_table() {
        let table = build_table();
        let smallest_key = table.encode_key(&[build_text(""), build_int64(i64::MIN)]);

        assert!(table.encode_start_key() < smallest_key);
    }

    #[test]
    fn encode_values_should_start_text_with_text_tag() {
        let table = build_table();

        let encoded = table.encode_values(&[build_text("a")]);

        assert_eq!(encoded[0], ValueType::Text as u8);
    }

    #[test]
    fn encode_values_should_start_int64_with_int64_tag() {
        let table = build_table();

        let encoded = table.encode_values(&[build_int64(1)]);

        assert_eq!(encoded[0], ValueType::Int64 as u8);
    }

    #[test]
    fn encode_values_should_end_text_with_zero() {
        let table = build_table();

        let encoded = table.encode_values(&[build_text("hello")]);

        assert_eq!(encoded, b"\x01hello\x00");
    }

    #[test]
    fn encode_values_should_escape_zero_byte() {
        let table = build_table();

        let encoded = table.encode_values(&[build_text("\u{0}")]);

        assert_eq!(encoded, [0x01, 0x01, 0x01, 0x00]);
    }

    #[test]
    fn encode_values_should_escape_escape_byte() {
        let table = build_table();

        let encoded = table.encode_values(&[build_text("\u{1}")]);

        assert_eq!(encoded, [0x01, 0x01, 0x02, 0x00]);
    }

    #[test]
    fn encode_values_should_write_int64_big_endian_with_sign_bit_flipped() {
        let table = build_table();

        let encoded = table.encode_values(&[build_int64(-2)]);

        assert_eq!(
            encoded,
            [0x02, 0x7f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe]
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_missing_column() {
        let table = build_table();
        let record = Record::new().add_text("pk_text", "a");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::MissingColumn(column)) if column == "pk_int64")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_extra_column() {
        let table = build_table();
        let record = build_primary_key_record().add_text("field_text", "x");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::ExtraColumn(column)) if column == "field_text")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_unknown_column() {
        let table = build_table();
        let record = build_primary_key_record().add_text("unknown_field", "x");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::ExtraColumn(column)) if column == "unknown_field")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_duplicate_column() {
        let table = build_table();
        let record = build_primary_key_record().add_text("pk_text", "b");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::DuplicateColumn(column)) if column == "pk_text")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_wrong_type() {
        let table = build_table();
        let record = Record::new()
            .add_int64("pk_text", 1)
            .add_int64("pk_int64", 1);

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::WrongType(column)) if column == "pk_text")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reorder_into_schema_order() {
        let table = build_table();
        let record = Record::new()
            .add_int64("pk_int64", 1)
            .add_text("pk_text", "a");

        let values = table.extract_primary_key_values(&record).unwrap();

        assert_eq!(values, vec![build_text("a"), build_int64(1)]);
    }

    #[test]
    fn extract_row_values_should_reject_missing_column() {
        let table = build_table();
        let record = build_primary_key_record().add_text("field_text", "x");

        assert!(
            matches!(table.extract_row_values(&record), Err(Error::MissingColumn(column)) if column == "field_int64")
        );
    }

    #[test]
    fn extract_row_values_should_reorder_into_schema_order() {
        let table = build_table();
        let record = Record::new()
            .add_int64("field_int64", 9)
            .add_text("field_text", "x")
            .add_int64("pk_int64", 1)
            .add_text("pk_text", "a");

        let values = table.extract_row_values(&record).unwrap();

        assert_eq!(
            values,
            vec![
                build_text("a"),
                build_int64(1),
                build_text("x"),
                build_int64(9)
            ]
        );
    }

    #[test]
    fn find_index_should_reject_empty_bound() {
        let table = build_indexed_table();

        assert_eq!(table.find_index(&[&Record::new()]), None);
    }

    #[test]
    fn find_index_should_reject_column_after_leading_column() {
        let table = build_indexed_table();
        let record = Record::new().add_int64("pk_int64", 1);

        assert_eq!(table.find_index(&[&record]), None);
    }

    #[test]
    fn find_index_should_reject_bounds_on_different_indexes() {
        let table = build_indexed_table();
        let primary_key_bound = Record::new().add_text("pk_text", "a");
        let field_bound = Record::new().add_text("field_text", "x");

        assert_eq!(table.find_index(&[&primary_key_bound, &field_bound]), None);
    }

    #[test]
    fn find_index_should_choose_primary_key_without_bounds() {
        let table = build_indexed_table();

        assert_eq!(table.find_index(&[]), Some(IndexId::PrimaryKey));
    }

    #[test]
    fn find_index_should_choose_primary_key_for_full_primary_key() {
        let table = build_indexed_table();

        assert_eq!(
            table.find_index(&[&build_primary_key_record()]),
            Some(IndexId::PrimaryKey)
        );
    }

    #[test]
    fn find_index_should_choose_primary_key_for_leading_column() {
        let table = build_indexed_table();
        let record = Record::new().add_text("pk_text", "a");

        assert_eq!(table.find_index(&[&record]), Some(IndexId::PrimaryKey));
    }

    #[test]
    fn find_index_should_choose_secondary_index_for_its_columns() {
        let table = build_indexed_table();
        let record = Record::new().add_text("field_text", "x");

        assert_eq!(table.find_index(&[&record]), Some(IndexId::Secondary(0)));
    }

    #[test]
    fn find_index_should_ignore_column_order_in_bound() {
        let table = build_table()
            .add_index(&["field_text", "field_int64"])
            .unwrap();
        let record = Record::new()
            .add_int64("field_int64", 9)
            .add_text("field_text", "x");

        assert_eq!(table.find_index(&[&record]), Some(IndexId::Secondary(0)));
    }

    #[test]
    fn get_should_return_none_for_missing_column() {
        let record = Record::new().add_text("pk_text", "a");

        assert_eq!(record.get("field_text"), None);
    }

    #[test]
    fn get_should_return_added_text() {
        let record = Record::new().add_text("pk_text", "a");

        assert_eq!(record.get("pk_text"), Some(&build_text("a")));
    }

    #[test]
    fn get_should_return_added_int64() {
        let record = Record::new().add_int64("pk_int64", 3);

        assert_eq!(record.get("pk_int64"), Some(&build_int64(3)));
    }

    #[test]
    fn is_key_in_index_should_reject_row_key() {
        let table = build_indexed_table();
        let (row_key, _) = table.encode_row(&build_row_values());

        assert!(!table.is_key_in_index(IndexId::Secondary(0), &row_key));
    }

    #[test]
    fn is_key_in_index_should_accept_index_key() {
        let table = build_indexed_table();
        let index_key = table.encode_index_keys(&build_row_values()).remove(0);

        assert!(table.is_key_in_index(IndexId::Secondary(0), &index_key));
    }

    #[test]
    fn is_key_in_table_should_reject_key_of_next_table() {
        let table = build_table();
        let next_table = build_table().with_prefix(table.prefix() + 1);

        assert!(!table.is_key_in_table(&next_table.encode_key(&[build_text("a"), build_int64(1)])));
    }

    #[test]
    fn is_key_in_table_should_accept_own_key() {
        let table = build_table();

        assert!(table.is_key_in_table(&table.encode_key(&[build_text("a"), build_int64(1)])));
    }

    #[test]
    fn new_should_reject_empty_primary_key() {
        let columns = vec![Column::new("pk_text", ValueType::Text)];

        assert!(matches!(
            TableDef::new("t1", columns, 0),
            Err(Error::InvalidSchema(_))
        ));
    }

    #[test]
    fn new_should_reject_primary_key_longer_than_columns() {
        let columns = vec![Column::new("pk_text", ValueType::Text)];

        assert!(matches!(
            TableDef::new("t1", columns, 2),
            Err(Error::InvalidSchema(_))
        ));
    }

    #[test]
    fn new_should_reject_duplicate_column() {
        let columns = vec![
            Column::new("pk_text", ValueType::Text),
            Column::new("pk_text", ValueType::Int64),
        ];

        assert!(matches!(
            TableDef::new("t1", columns, 1),
            Err(Error::InvalidSchema(_))
        ));
    }

    #[test]
    fn new_should_keep_name() {
        let table = build_table();

        assert_eq!(table.name(), "t1");
    }

    fn build_table() -> TableDef {
        let columns = vec![
            Column::new("pk_text", ValueType::Text),
            Column::new("pk_int64", ValueType::Int64),
            Column::new("field_text", ValueType::Text),
            Column::new("field_int64", ValueType::Int64),
        ];
        let table = TableDef::new("t1", columns, 2).unwrap();

        table.with_prefix(0x01020304)
    }

    fn build_indexed_table() -> TableDef {
        build_table()
            .add_index(&["field_text"])
            .unwrap()
            .with_prefix(100)
    }

    fn build_row_values() -> Vec<Value> {
        vec![
            build_text("a"),
            build_int64(1),
            build_text("x"),
            build_int64(9),
        ]
    }

    fn build_primary_key_record() -> Record {
        Record::new()
            .add_text("pk_text", "a")
            .add_int64("pk_int64", 1)
    }

    fn build_text(text: &str) -> Value {
        Value::Text(text.to_string())
    }

    fn build_int64(value: i64) -> Value {
        Value::Int64(value)
    }
}
