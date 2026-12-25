use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueType {
    Bytes,
    Int64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Bytes(Vec<u8>),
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
}

impl Value {
    pub fn value_type(&self) -> ValueType {
        match self {
            Value::Bytes(_) => ValueType::Bytes,
            Value::Int64(_) => ValueType::Int64,
        }
    }
}

impl Record {
    pub fn new() -> Record {
        Record::default()
    }

    pub fn add_bytes(self, column: &str, bytes: &[u8]) -> Record {
        self.add(column, Value::Bytes(bytes.to_vec()))
    }

    pub fn add_int64(self, column: &str, int64: i64) -> Record {
        self.add(column, Value::Int64(int64))
    }

    pub fn get(&self, column: &str) -> Option<&Value> {
        let index = self.columns.iter().position(|name| name == column)?;

        Some(&self.values[index])
    }

    fn add(mut self, column: &str, value: Value) -> Record {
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
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn prefix(&self) -> u32 {
        self.prefix
    }

    pub(crate) fn with_prefix(mut self, prefix: u32) -> TableDef {
        self.prefix = prefix;
        self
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
        let mut key = self.prefix.to_be_bytes().to_vec();

        key.extend(self.encode_values(primary_key_values));
        key
    }

    pub fn encode_values(&self, values: &[Value]) -> Vec<u8> {
        let mut encoded = Vec::new();

        for value in values {
            write_value(&mut encoded, value);
        }

        encoded
    }

    pub fn decode_values(&self, mut encoded: &[u8]) -> Result<Vec<Value>> {
        let value_columns = self.value_columns();
        let mut values = Vec::with_capacity(value_columns.len());

        for column in value_columns {
            let (value, rest) = read_value(encoded, column.value_type)?;

            values.push(value);
            encoded = rest;
        }

        if !encoded.is_empty() {
            return Err(Error::Corrupt);
        }

        Ok(values)
    }

    fn primary_key_columns(&self) -> &[Column] {
        &self.columns[..self.primary_key_column_count]
    }

    fn value_columns(&self) -> &[Column] {
        &self.columns[self.primary_key_column_count..]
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

fn write_value(encoded: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Bytes(bytes) => {
            let len = u16::try_from(bytes.len()).expect("bytes value is shorter than 64 KiB");

            encoded.extend_from_slice(&len.to_le_bytes());
            encoded.extend_from_slice(bytes);
        }
        Value::Int64(int64) => encoded.extend_from_slice(&int64.to_le_bytes()),
    }
}

fn read_value(encoded: &[u8], value_type: ValueType) -> Result<(Value, &[u8])> {
    match value_type {
        ValueType::Bytes => {
            let (len_bytes, rest) = encoded.split_first_chunk::<2>().ok_or(Error::Corrupt)?;
            let len = usize::from(u16::from_le_bytes(*len_bytes));

            if rest.len() < len {
                return Err(Error::Corrupt);
            }

            let (bytes, rest) = rest.split_at(len);

            Ok((Value::Bytes(bytes.to_vec()), rest))
        }
        ValueType::Int64 => {
            let (int64_bytes, rest) = encoded.split_first_chunk::<8>().ok_or(Error::Corrupt)?;

            Ok((Value::Int64(i64::from_le_bytes(*int64_bytes)), rest))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_row_should_return_record_in_schema_order() {
        let table = build_table();
        let (_, encoded) = table.encode_row(&[
            build_bytes("a"),
            build_int64(1),
            build_bytes("x"),
            build_int64(9),
        ]);

        let record = table
            .decode_row(vec![build_bytes("a"), build_int64(1)], &encoded)
            .unwrap();

        assert_eq!(
            record,
            Record::new()
                .add_bytes("k1", b"a")
                .add_int64("k2", 1)
                .add_bytes("v1", b"x")
                .add_int64("v2", 9)
        );
    }

    #[test]
    fn decode_values_should_reject_truncated_bytes() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_bytes("hello"), build_int64(1)]);
        encoded.truncate(4);

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_truncated_int64() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_bytes("hello"), build_int64(1)]);
        encoded.pop();

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_reject_trailing_bytes() {
        let table = build_table();
        let mut encoded = table.encode_values(&[build_bytes("hello"), build_int64(1)]);
        encoded.push(0);

        assert!(matches!(table.decode_values(&encoded), Err(Error::Corrupt)));
    }

    #[test]
    fn decode_values_should_read_encoded_values() {
        let table = build_table();
        let values = vec![build_bytes("hello"), build_int64(-5)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn decode_values_should_read_empty_bytes() {
        let table = build_table();
        let values = vec![build_bytes(""), build_int64(0)];

        let decoded = table.decode_values(&table.encode_values(&values)).unwrap();

        assert_eq!(decoded, values);
    }

    #[test]
    fn encode_key_should_start_with_big_endian_prefix() {
        let table = build_table();

        let key = table.encode_key(&[build_bytes("a"), build_int64(1)]);

        assert_eq!(key[..4], [0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn encode_key_should_append_primary_key_values_after_prefix() {
        let table = build_table();

        let key = table.encode_key(&[build_bytes("ab"), build_int64(1)]);

        assert_eq!(key[4..6], 2u16.to_le_bytes());
        assert_eq!(&key[6..8], b"ab");
        assert_eq!(key[8..], 1i64.to_le_bytes());
    }

    #[test]
    fn encode_row_should_put_primary_key_in_key() {
        let table = build_table();
        let row_values = [
            build_bytes("a"),
            build_int64(1),
            build_bytes("x"),
            build_int64(9),
        ];

        let (key, encoded) = table.encode_row(&row_values);

        assert_eq!(key, table.encode_key(&row_values[..2]));
        assert_eq!(encoded, table.encode_values(&row_values[2..]));
    }

    #[test]
    fn encode_values_should_write_bytes_with_length() {
        let table = build_table();

        let encoded = table.encode_values(&[build_bytes("hello")]);

        assert_eq!(encoded[..2], 5u16.to_le_bytes());
        assert_eq!(&encoded[2..], b"hello");
    }

    #[test]
    fn encode_values_should_write_int64_in_eight_bytes() {
        let table = build_table();

        let encoded = table.encode_values(&[build_int64(-2)]);

        assert_eq!(encoded, (-2i64).to_le_bytes());
    }

    #[test]
    fn extract_primary_key_values_should_reject_missing_column() {
        let table = build_table();
        let record = Record::new().add_bytes("k1", b"a");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::MissingColumn(column)) if column == "k2")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_extra_column() {
        let table = build_table();
        let record = build_primary_key_record().add_bytes("v1", b"x");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::ExtraColumn(column)) if column == "v1")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_unknown_column() {
        let table = build_table();
        let record = build_primary_key_record().add_bytes("nope", b"x");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::ExtraColumn(column)) if column == "nope")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_duplicate_column() {
        let table = build_table();
        let record = build_primary_key_record().add_bytes("k1", b"b");

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::DuplicateColumn(column)) if column == "k1")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reject_wrong_type() {
        let table = build_table();
        let record = Record::new().add_int64("k1", 1).add_int64("k2", 1);

        assert!(
            matches!(table.extract_primary_key_values(&record), Err(Error::WrongType(column)) if column == "k1")
        );
    }

    #[test]
    fn extract_primary_key_values_should_reorder_into_schema_order() {
        let table = build_table();
        let record = Record::new().add_int64("k2", 1).add_bytes("k1", b"a");

        let values = table.extract_primary_key_values(&record).unwrap();

        assert_eq!(values, vec![build_bytes("a"), build_int64(1)]);
    }

    #[test]
    fn extract_row_values_should_reject_missing_column() {
        let table = build_table();
        let record = build_primary_key_record().add_bytes("v1", b"x");

        assert!(
            matches!(table.extract_row_values(&record), Err(Error::MissingColumn(column)) if column == "v2")
        );
    }

    #[test]
    fn extract_row_values_should_reorder_into_schema_order() {
        let table = build_table();
        let record = Record::new()
            .add_int64("v2", 9)
            .add_bytes("v1", b"x")
            .add_int64("k2", 1)
            .add_bytes("k1", b"a");

        let values = table.extract_row_values(&record).unwrap();

        assert_eq!(
            values,
            vec![
                build_bytes("a"),
                build_int64(1),
                build_bytes("x"),
                build_int64(9)
            ]
        );
    }

    #[test]
    fn get_should_return_none_for_missing_column() {
        let record = Record::new().add_bytes("k1", b"a");

        assert_eq!(record.get("v1"), None);
    }

    #[test]
    fn get_should_return_added_bytes() {
        let record = Record::new().add_bytes("k1", b"a");

        assert_eq!(record.get("k1"), Some(&build_bytes("a")));
    }

    #[test]
    fn get_should_return_added_int64() {
        let record = Record::new().add_int64("k2", 3);

        assert_eq!(record.get("k2"), Some(&build_int64(3)));
    }

    #[test]
    fn new_should_reject_empty_primary_key() {
        let columns = vec![Column::new("k1", ValueType::Bytes)];

        assert!(matches!(
            TableDef::new("t1", columns, 0),
            Err(Error::InvalidSchema(_))
        ));
    }

    #[test]
    fn new_should_reject_primary_key_longer_than_columns() {
        let columns = vec![Column::new("k1", ValueType::Bytes)];

        assert!(matches!(
            TableDef::new("t1", columns, 2),
            Err(Error::InvalidSchema(_))
        ));
    }

    #[test]
    fn new_should_reject_duplicate_column() {
        let columns = vec![
            Column::new("k1", ValueType::Bytes),
            Column::new("k1", ValueType::Int64),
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
            Column::new("k1", ValueType::Bytes),
            Column::new("k2", ValueType::Int64),
            Column::new("v1", ValueType::Bytes),
            Column::new("v2", ValueType::Int64),
        ];
        let table = TableDef::new("t1", columns, 2).unwrap();

        table.with_prefix(0x01020304)
    }

    fn build_primary_key_record() -> Record {
        Record::new().add_bytes("k1", b"a").add_int64("k2", 1)
    }

    fn build_bytes(text: &str) -> Value {
        Value::Bytes(text.as_bytes().to_vec())
    }

    fn build_int64(value: i64) -> Value {
        Value::Int64(value)
    }
}
