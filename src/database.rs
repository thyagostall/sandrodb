use std::ops::Bound;
use std::path::Path;

use crate::btree::{Comparison, InsertOutcome, RemoveOutcome, UpdateMode};
use crate::error::{Error, Result};
use crate::kv::{Kv, KvTransaction, RecordingCursor};
use crate::table::{Column, IndexId, Infinity, Record, TableDef, Value, ValueType};

const META_PREFIX: u32 = 1;
const SCHEMA_PREFIX: u32 = 2;
const FIRST_USER_PREFIX: u32 = 1000;

const NEXT_PREFIX_KEY: &[u8] = b"next_prefix";

pub struct Database {
    kv: Kv,
}

pub struct DatabaseTransaction<'a> {
    kv_transaction: KvTransaction<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Ascending,
    Descending,
}

pub struct Scanner<'a> {
    kv_transaction: &'a KvTransaction<'a>,
    cursor: RecordingCursor<'a>,
    table_def: TableDef,
    index: IndexId,
    direction: Direction,
    stop_key: Bound<Vec<u8>>,
    is_finished: bool,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Database> {
        Ok(Database {
            kv: Kv::open(path)?,
        })
    }

    pub fn begin(&self) -> DatabaseTransaction<'_> {
        DatabaseTransaction {
            kv_transaction: self.kv.begin(),
        }
    }
}

impl DatabaseTransaction<'_> {
    pub fn create_table(&mut self, table_def: TableDef) -> Result<()> {
        reject_reserved_name(table_def.name())?;

        if self.find_table_def(table_def.name())?.is_some() {
            return Err(Error::TableExists(table_def.name().to_string()));
        }

        let prefix = self.read_next_prefix()?;
        let table_def = table_def.with_prefix(prefix);

        self.write_next_prefix(prefix + table_def.count_prefixes())?;
        self.write_table_def(&table_def, UpdateMode::InsertOnly)
    }

    pub fn create_index(&mut self, table: &str, column_names: &[&str]) -> Result<()> {
        reject_reserved_name(table)?;

        let prefix = self.read_next_prefix()?;
        let table_def = self
            .load_table_def(table)?
            .add_prefixed_index(column_names, prefix)?;

        self.write_next_prefix(prefix + 1)?;
        self.write_table_def(&table_def, UpdateMode::UpdateOnly)?;

        let new_index_position = table_def.count_indexes() - 1;
        let index_keys = self.encode_existing_index_keys(&table_def, new_index_position)?;

        for index_key in index_keys {
            self.kv_transaction
                .insert(&index_key, &[], UpdateMode::Upsert)?;
        }

        Ok(())
    }

    pub fn drop_table(&mut self, table: &str) -> Result<()> {
        reject_reserved_name(table)?;

        let table_def = self.load_table_def(table)?;
        let schema_primary_key = Record::new().add_bytes("name", table.as_bytes());

        delete_row(
            &mut self.kv_transaction,
            &build_schema_table_def(),
            &schema_primary_key,
        )?;

        for index in table_def.index_ids() {
            while let Some(key) = self.find_first_key(&table_def, index)? {
                self.kv_transaction.remove(&key)?;
            }
        }

        Ok(())
    }

    pub fn get(&self, table: &str, primary_key: &Record) -> Result<Option<Record>> {
        read_row(
            &self.kv_transaction,
            &self.load_table_def(table)?,
            primary_key,
        )
    }

    pub fn scan(
        &self,
        table: &str,
        low: Bound<&Record>,
        high: Bound<&Record>,
        direction: Direction,
    ) -> Result<Scanner<'_>> {
        let table_def = self.load_table_def(table)?;

        let bound_records: Vec<&Record> = [low, high]
            .into_iter()
            .filter_map(find_bound_record)
            .collect();
        let index = table_def
            .find_index(&bound_records)
            .ok_or_else(|| Error::IndexNotFound(describe_bound_columns(&bound_records)))?;

        self.read_index_range(table_def, index, low, high, direction)
    }

    pub(crate) fn read_index_range(
        &self,
        table_def: TableDef,
        index: IndexId,
        low: Bound<&Record>,
        high: Bound<&Record>,
        direction: Direction,
    ) -> Result<Scanner<'_>> {
        let low_key = encode_bound_key(
            &table_def,
            index,
            low,
            Infinity::Negative,
            Infinity::Positive,
        )?;

        let high_key = encode_bound_key(
            &table_def,
            index,
            high,
            Infinity::Positive,
            Infinity::Negative,
        )?;

        let (start_key, comparison, stop_key) = match direction {
            Direction::Ascending => match low_key {
                Bound::Included(key) => (key, Comparison::GreaterEqual, high_key),
                Bound::Excluded(key) => (key, Comparison::Greater, high_key),
                Bound::Unbounded => (
                    table_def.encode_index_start_key(index),
                    Comparison::GreaterEqual,
                    high_key,
                ),
            },
            Direction::Descending => match high_key {
                Bound::Included(key) => (key, Comparison::LessEqual, low_key),
                Bound::Excluded(key) => (key, Comparison::Less, low_key),
                Bound::Unbounded => (
                    table_def.encode_index_end_key(index),
                    Comparison::Less,
                    low_key,
                ),
            },
        };

        Ok(Scanner {
            kv_transaction: &self.kv_transaction,
            cursor: self.kv_transaction.seek(&start_key, comparison)?,
            table_def,
            index,
            direction,
            stop_key,
            is_finished: false,
        })
    }

    pub fn insert(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(
            &mut self.kv_transaction,
            &table_def,
            row,
            UpdateMode::InsertOnly,
        )
    }

    pub fn update(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(
            &mut self.kv_transaction,
            &table_def,
            row,
            UpdateMode::UpdateOnly,
        )
    }

    pub fn upsert(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(
            &mut self.kv_transaction,
            &table_def,
            row,
            UpdateMode::Upsert,
        )
    }

    pub fn delete(&mut self, table: &str, primary_key: &Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        delete_row(&mut self.kv_transaction, &table_def, primary_key)
    }

    pub fn commit(self) -> Result<()> {
        self.kv_transaction.commit()
    }

    pub fn abort(self) {
        self.kv_transaction.abort();
    }

    fn find_first_key(&self, table_def: &TableDef, index: IndexId) -> Result<Option<Vec<u8>>> {
        let mut cursor = self.kv_transaction.seek(
            &table_def.encode_index_start_key(index),
            Comparison::GreaterEqual,
        )?;

        let Some((key, _)) = cursor.next().transpose()? else {
            return Ok(None);
        };

        if !table_def.is_key_in_index(index, key) {
            return Ok(None);
        }

        Ok(Some(key.to_vec()))
    }

    fn encode_existing_index_keys(
        &self,
        table_def: &TableDef,
        index_position: usize,
    ) -> Result<Vec<Vec<u8>>> {
        let cursor = self
            .kv_transaction
            .seek(&table_def.encode_start_key(), Comparison::GreaterEqual)?;

        let mut index_keys = Vec::new();

        for entry in cursor {
            let (key, encoded) = entry?;

            if !table_def.is_key_in_table(key) {
                break;
            }

            let row_values = table_def.decode_row_values(key, encoded)?;
            index_keys.push(table_def.encode_secondary_index_key(index_position, &row_values));
        }

        Ok(index_keys)
    }

    fn write_table_def(&mut self, table_def: &TableDef, mode: UpdateMode) -> Result<()> {
        let schema_row = Record::new()
            .add_bytes("name", table_def.name().as_bytes())
            .add_bytes(
                "def",
                &serde_json::to_vec(table_def).expect("table definitions serialize"),
            );

        write_row(
            &mut self.kv_transaction,
            &build_schema_table_def(),
            schema_row,
            mode,
        )?;
        Ok(())
    }

    fn write_next_prefix(&mut self, next_prefix: u32) -> Result<()> {
        let counter_row = Record::new()
            .add_bytes("key", NEXT_PREFIX_KEY)
            .add_bytes("val", &next_prefix.to_le_bytes());

        write_row(
            &mut self.kv_transaction,
            &build_meta_table_def(),
            counter_row,
            UpdateMode::Upsert,
        )?;
        Ok(())
    }

    pub(crate) fn load_table_def(&self, name: &str) -> Result<TableDef> {
        self.find_table_def(name)?
            .ok_or_else(|| Error::TableNotFound(name.to_string()))
    }

    fn find_table_def(&self, name: &str) -> Result<Option<TableDef>> {
        let primary_key = Record::new().add_bytes("name", name.as_bytes());

        let Some(schema_row) = read_row(
            &self.kv_transaction,
            &build_schema_table_def(),
            &primary_key,
        )?
        else {
            return Ok(None);
        };

        let Some(Value::Bytes(def_json)) = schema_row.get("def") else {
            return Err(Error::Corrupt);
        };

        serde_json::from_slice(def_json)
            .map(Some)
            .map_err(|_| Error::Corrupt)
    }

    fn read_next_prefix(&self) -> Result<u32> {
        let primary_key = Record::new().add_bytes("key", NEXT_PREFIX_KEY);

        let Some(counter_row) =
            read_row(&self.kv_transaction, &build_meta_table_def(), &primary_key)?
        else {
            return Ok(FIRST_USER_PREFIX);
        };

        let Some(Value::Bytes(counter_bytes)) = counter_row.get("val") else {
            return Err(Error::Corrupt);
        };

        let prefix_bytes = counter_bytes
            .as_slice()
            .try_into()
            .map_err(|_| Error::Corrupt)?;

        Ok(u32::from_le_bytes(prefix_bytes))
    }
}

fn read_row(
    kv_transaction: &KvTransaction,
    table_def: &TableDef,
    primary_key: &Record,
) -> Result<Option<Record>> {
    let primary_key_values = table_def.extract_primary_key_values(primary_key)?;

    let Some(encoded) = kv_transaction.get(&table_def.encode_key(&primary_key_values))? else {
        return Ok(None);
    };

    table_def.decode_row(primary_key_values, encoded).map(Some)
}

fn reject_reserved_name(name: &str) -> Result<()> {
    if name.starts_with('@') {
        return Err(Error::InvalidSchema(format!(
            "table names starting with @ are reserved: {name}"
        )));
    }

    Ok(())
}

fn delete_row(
    kv_transaction: &mut KvTransaction,
    table_def: &TableDef,
    primary_key: &Record,
) -> Result<bool> {
    let primary_key_values = table_def.extract_primary_key_values(primary_key)?;
    let key = table_def.encode_key(&primary_key_values);

    let RemoveOutcome::Removed(old_val) = kv_transaction.remove(&key)? else {
        return Ok(false);
    };

    remove_index_keys(
        kv_transaction,
        table_def,
        &table_def.decode_row_values(&key, &old_val)?,
    )?;
    Ok(true)
}

fn find_bound_record(bound: Bound<&Record>) -> Option<&Record> {
    match bound {
        Bound::Included(record) | Bound::Excluded(record) => Some(record),
        Bound::Unbounded => None,
    }
}

fn describe_bound_columns(bound_records: &[&Record]) -> String {
    bound_records
        .iter()
        .map(|record| record.column_names().join(", "))
        .collect::<Vec<String>>()
        .join(" / ")
}

fn encode_bound_key(
    table_def: &TableDef,
    index: IndexId,
    bound: Bound<&Record>,
    included_infinity: Infinity,
    excluded_infinity: Infinity,
) -> Result<Bound<Vec<u8>>> {
    Ok(match bound {
        Bound::Included(record) => {
            Bound::Included(table_def.encode_index_bound(index, record, included_infinity)?)
        }
        Bound::Excluded(record) => {
            Bound::Excluded(table_def.encode_index_bound(index, record, excluded_infinity)?)
        }
        Bound::Unbounded => Bound::Unbounded,
    })
}

fn write_row(
    kv_transaction: &mut KvTransaction,
    table_def: &TableDef,
    row: Record,
    mode: UpdateMode,
) -> Result<bool> {
    let row_values = table_def.extract_row_values(&row)?;
    let (key, encoded) = table_def.encode_row(&row_values);

    match kv_transaction.insert(&key, &encoded, mode)? {
        InsertOutcome::Skipped => return Ok(false),
        InsertOutcome::Inserted => {}
        InsertOutcome::Updated(old_val) => {
            remove_index_keys(
                kv_transaction,
                table_def,
                &table_def.decode_row_values(&key, &old_val)?,
            )?;
        }
    }

    insert_index_keys(kv_transaction, table_def, &row_values)?;
    Ok(true)
}

fn insert_index_keys(
    kv_transaction: &mut KvTransaction,
    table_def: &TableDef,
    row_values: &[Value],
) -> Result<()> {
    for index_key in table_def.encode_index_keys(row_values) {
        kv_transaction.insert(&index_key, &[], UpdateMode::Upsert)?;
    }

    Ok(())
}

fn remove_index_keys(
    kv_transaction: &mut KvTransaction,
    table_def: &TableDef,
    row_values: &[Value],
) -> Result<()> {
    for index_key in table_def.encode_index_keys(row_values) {
        kv_transaction.remove(&index_key)?;
    }

    Ok(())
}

fn build_meta_table_def() -> TableDef {
    build_internal_table_def("@meta", "key", "val", META_PREFIX)
}

fn build_schema_table_def() -> TableDef {
    build_internal_table_def("@table", "name", "def", SCHEMA_PREFIX)
}

fn build_internal_table_def(
    name: &str,
    key_column: &str,
    value_column: &str,
    prefix: u32,
) -> TableDef {
    let columns = vec![
        Column::new(key_column, ValueType::Bytes),
        Column::new(value_column, ValueType::Bytes),
    ];

    TableDef::new(name, columns, 1)
        .expect("internal tables are valid")
        .with_prefix(prefix)
}

impl Scanner<'_> {
    fn is_in_range(&self, key: &[u8]) -> bool {
        if !self.table_def.is_key_in_index(self.index, key) {
            return false;
        }

        match (&self.stop_key, self.direction) {
            (Bound::Unbounded, _) => true,
            (Bound::Included(stop_key), Direction::Ascending) => key <= stop_key.as_slice(),
            (Bound::Excluded(stop_key), Direction::Ascending) => key < stop_key.as_slice(),
            (Bound::Included(stop_key), Direction::Descending) => key >= stop_key.as_slice(),
            (Bound::Excluded(stop_key), Direction::Descending) => key > stop_key.as_slice(),
        }
    }

    fn read_next_row(&mut self) -> Result<Option<Record>> {
        let Some((key, val)) = self.cursor.next().transpose()? else {
            return Ok(None);
        };

        if !self.is_in_range(key) {
            return Ok(None);
        }

        let primary_key_values = self.table_def.decode_index_key(self.index, key)?;

        if self.index == IndexId::PrimaryKey {
            return self.table_def.decode_row(primary_key_values, val).map(Some);
        }

        let row_key = self.table_def.encode_key(&primary_key_values);
        let row_val = self.kv_transaction.get(&row_key)?.ok_or(Error::Corrupt)?;

        self.table_def
            .decode_row(primary_key_values, row_val)
            .map(Some)
    }
}

impl Iterator for Scanner<'_> {
    type Item = Result<Record>;

    fn next(&mut self) -> Option<Result<Record>> {
        if self.is_finished {
            return None;
        }

        let row = self.read_next_row().transpose();

        if !matches!(row, Some(Ok(_))) {
            self.is_finished = true;
        }

        row
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Bound::{Excluded, Included, Unbounded};

    use super::*;
    use crate::node::MAX_KEY_SIZE;
    use crate::test_helpers::temp_path;

    #[test]
    fn abort_should_discard_row_and_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.abort();

        let tx = db.begin();
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
        assert!(collect_age_index_keys(&tx).is_empty());
    }

    #[test]
    fn commit_should_fail_after_failed_index_key_insert() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let name = "a".repeat(MAX_KEY_SIZE - 6);
        let mut tx = db.begin();
        let inserted = tx.insert("users", build_user_row(&name, 30));

        assert!(matches!(inserted, Err(Error::KeyInvalid)));
        assert!(matches!(tx.commit(), Err(Error::TransactionAborted)));

        let tx = db.begin();
        assert_eq!(
            tx.get("users", &build_user_primary_key(&name)).unwrap(),
            None
        );
    }

    #[test]
    fn commit_should_fail_when_concurrent_commit_updates_read_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut setup_tx = db.begin();
        setup_tx.insert("users", build_user_row("ana", 30)).unwrap();
        setup_tx.commit().unwrap();

        let mut reader = db.begin();
        let mut writer = db.begin();
        reader.get("users", &build_user_primary_key("ana")).unwrap();
        reader.insert("users", build_user_row("bob", 31)).unwrap();

        writer.update("users", build_user_row("ana", 40)).unwrap();
        writer.commit().unwrap();

        assert!(matches!(reader.commit(), Err(Error::Conflict)));
    }

    #[test]
    fn commit_should_persist_row_and_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();
        tx.commit().unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
        assert_eq!(
            collect_age_index_keys(&tx),
            [build_age_index_key("ana", 30)]
        );
    }

    #[test]
    fn create_index_should_reject_reserved_name() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let created = tx.create_index("@schema", &["def"]);

        assert!(matches!(created, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn create_index_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let created = tx.create_index("users", &["age"]);

        assert!(matches!(created, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn create_index_should_reject_unknown_column() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let created = tx.create_index("users", &["email"]);

        assert!(matches!(created, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn create_index_should_reject_existing_index() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        let created = tx.create_index("users", &["age"]);

        assert!(matches!(created, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn create_index_should_give_index_next_free_prefix() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        tx.create_table(build_users_table_def("admins")).unwrap();

        tx.create_index("users", &["age"]).unwrap();

        let table_def = tx.load_table_def("users").unwrap();
        let index_keys =
            table_def.encode_index_keys(&[Value::Bytes(b"ana".to_vec()), Value::Int64(30)]);

        assert_eq!(index_keys[0][..4], (FIRST_USER_PREFIX + 2).to_be_bytes());
    }

    #[test]
    fn create_index_should_keep_its_prefix_from_next_table() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        tx.create_index("users", &["age"]).unwrap();
        tx.create_table(build_users_table_def("admins")).unwrap();

        assert_eq!(
            tx.load_table_def("admins").unwrap().prefix(),
            FIRST_USER_PREFIX + 2
        );
    }

    #[test]
    fn create_index_should_index_existing_rows() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();

        tx.create_index("users", &["age"]).unwrap();

        assert_eq!(scan_user_names_by_age(&tx, 3), ["c"]);
    }

    #[test]
    fn create_index_should_index_rows_inserted_later() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        tx.create_index("users", &["age"]).unwrap();

        tx.insert("users", build_user_row("ana", 30)).unwrap();

        assert_eq!(scan_user_names_by_age(&tx, 30), ["ana"]);
    }

    #[test]
    fn create_index_should_keep_index_after_reopen() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();

        tx.create_index("users", &["age"]).unwrap();
        tx.commit().unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        assert_eq!(scan_user_names_by_age(&tx, 3), ["c"]);
    }

    #[test]
    fn create_table_should_reject_reserved_name() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let created = tx.create_table(build_users_table_def("@users"));

        assert!(matches!(created, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn create_table_should_reject_existing_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("users")).unwrap();

        let created = tx.create_table(build_users_table_def("users"));

        assert!(matches!(created, Err(Error::TableExists(table)) if table == "users"));
    }

    #[test]
    fn create_table_should_start_prefixes_at_first_user_prefix() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        tx.create_table(build_users_table_def("users")).unwrap();

        assert_eq!(
            tx.load_table_def("users").unwrap().prefix(),
            FIRST_USER_PREFIX
        );
    }

    #[test]
    fn create_table_should_give_each_table_its_own_prefix() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        tx.create_table(build_users_table_def("users")).unwrap();
        tx.create_table(build_users_table_def("admins")).unwrap();

        assert_eq!(
            tx.load_table_def("admins").unwrap().prefix(),
            FIRST_USER_PREFIX + 1
        );
    }

    #[test]
    fn create_table_should_give_indexes_prefixes_after_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        tx.create_table(build_indexed_users_table_def("users"))
            .unwrap();

        let table_def = tx.load_table_def("users").unwrap();
        let index_keys =
            table_def.encode_index_keys(&[Value::Bytes(b"ana".to_vec()), Value::Int64(30)]);

        assert_eq!(index_keys[0][..4], (FIRST_USER_PREFIX + 1).to_be_bytes());
    }

    #[test]
    fn create_table_should_start_next_table_after_index_prefixes() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        tx.create_table(build_indexed_users_table_def("users"))
            .unwrap();
        tx.create_table(build_users_table_def("admins")).unwrap();

        assert_eq!(
            tx.load_table_def("admins").unwrap().prefix(),
            FIRST_USER_PREFIX + 2
        );
    }

    #[test]
    fn create_table_should_keep_rows_of_tables_apart() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("users")).unwrap();
        tx.create_table(build_users_table_def("admins")).unwrap();

        tx.insert("users", build_user_row("ana", 30)).unwrap();

        assert_eq!(
            tx.get("admins", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn create_table_should_keep_indexes_after_reopen() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();
        tx.create_table(build_indexed_users_table_def("users"))
            .unwrap();
        tx.commit().unwrap();
        drop(db);
        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        assert_eq!(
            tx.load_table_def("users").unwrap(),
            build_indexed_users_table_def("users").with_prefix(FIRST_USER_PREFIX)
        );
    }

    #[test]
    fn create_table_should_keep_schema_after_reopen() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("users")).unwrap();
        tx.commit().unwrap();
        drop(db);
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let inserted = tx.insert("users", build_user_row("ana", 30)).unwrap();

        assert!(inserted);
    }

    #[test]
    fn delete_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let deleted = tx.delete("users", &build_user_primary_key("ana"));

        assert!(matches!(deleted, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn delete_should_return_false_for_missing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let deleted = tx.delete("users", &build_user_primary_key("ana")).unwrap();

        assert!(!deleted);
    }

    #[test]
    fn delete_should_remove_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        let deleted = tx.delete("users", &build_user_primary_key("ana")).unwrap();

        assert!(deleted);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn delete_should_remove_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.delete("users", &build_user_primary_key("ana")).unwrap();

        assert!(collect_age_index_keys(&tx).is_empty());
    }

    #[test]
    fn drop_table_should_reject_reserved_name() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let dropped = tx.drop_table("@table");

        assert!(matches!(dropped, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn drop_table_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();

        let dropped = tx.drop_table("users");

        assert!(matches!(dropped, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn drop_table_should_remove_schema() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        tx.drop_table("users").unwrap();

        assert!(matches!(
            tx.get("users", &build_user_primary_key("a")),
            Err(Error::TableNotFound(_))
        ));
    }

    #[test]
    fn drop_table_should_remove_rows() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        let table_def = tx.load_table_def("users").unwrap();

        tx.drop_table("users").unwrap();

        assert_eq!(
            tx.find_first_key(&table_def, IndexId::PrimaryKey).unwrap(),
            None
        );
    }

    #[test]
    fn drop_table_should_remove_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.drop_table("users").unwrap();

        assert!(collect_age_index_keys(&tx).is_empty());
    }

    #[test]
    fn drop_table_should_remove_keys_of_index_created_later() {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let mut tx = db.begin();

        tx.create_table(build_users_table_def("admins")).unwrap();
        tx.insert("admins", build_user_row("a", 1)).unwrap();

        tx.create_index("users", &["age", "name"]).unwrap();
        let table_def = tx.load_table_def("users").unwrap();

        tx.drop_table("users").unwrap();

        for index in table_def.index_ids() {
            assert_eq!(tx.find_first_key(&table_def, index).unwrap(), None);
        }

        assert_eq!(
            tx.get("admins", &build_user_primary_key("a")).unwrap(),
            Some(build_user_row("a", 1))
        );
    }

    #[test]
    fn drop_table_should_keep_rows_of_other_tables() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("admins")).unwrap();
        tx.insert("admins", build_user_row("a", 1)).unwrap();

        tx.drop_table("users").unwrap();

        let scanner = tx
            .scan("admins", Unbounded, Unbounded, Direction::Ascending)
            .unwrap();
        assert_eq!(collect_user_names(scanner), ["a"]);
    }

    #[test]
    fn drop_table_should_keep_table_dropped_after_reopen() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        tx.drop_table("users").unwrap();
        tx.commit().unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        assert!(matches!(
            tx.get("users", &build_user_primary_key("a")),
            Err(Error::TableNotFound(_))
        ));
    }

    #[test]
    fn drop_table_should_let_table_be_created_again_empty() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        tx.drop_table("users").unwrap();

        tx.create_table(build_users_table_def("users")).unwrap();

        let scanner = tx
            .scan("users", Unbounded, Unbounded, Direction::Ascending)
            .unwrap();
        assert!(collect_user_names(scanner).is_empty());
    }

    #[test]
    fn get_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        let found = tx.get("users", &build_user_primary_key("ana"));

        assert!(matches!(found, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn get_should_reject_columns_outside_primary_key() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let tx = db.begin();

        let found = tx.get("users", &build_user_row("ana", 30));

        assert!(matches!(found, Err(Error::ExtraColumn(column)) if column == "age"));
    }

    #[test]
    fn get_should_return_none_for_missing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let tx = db.begin();

        let found = tx.get("users", &build_user_primary_key("ana")).unwrap();

        assert_eq!(found, None);
    }

    #[test]
    fn get_should_hide_row_committed_after_begin() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let reader = db.begin();
        let mut writer = db.begin();

        writer.insert("users", build_user_row("ana", 30)).unwrap();
        writer.commit().unwrap();

        assert_eq!(
            reader.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn get_should_return_full_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        let found = tx.get("users", &build_user_primary_key("ana")).unwrap();

        assert_eq!(found, Some(build_user_row("ana", 30)));
    }

    #[test]
    fn insert_should_reject_incomplete_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let inserted = tx.insert("users", build_user_primary_key("ana"));

        assert!(matches!(inserted, Err(Error::MissingColumn(column)) if column == "age"));
    }

    #[test]
    fn insert_should_skip_existing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        let inserted = tx.insert("users", build_user_row("ana", 31)).unwrap();

        assert!(!inserted);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn insert_should_keep_index_keys_of_existing_row() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.insert("users", build_user_row("ana", 31)).unwrap();

        assert_eq!(
            collect_age_index_keys(&tx),
            [build_age_index_key("ana", 30)]
        );
    }

    #[test]
    fn insert_should_add_new_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let inserted = tx.insert("users", build_user_row("ana", 30)).unwrap();

        assert!(inserted);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn insert_should_add_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        tx.insert("users", build_user_row("ana", 30)).unwrap();

        assert_eq!(
            collect_age_index_keys(&tx),
            [build_age_index_key("ana", 30)]
        );
    }

    #[test]
    fn insert_should_keep_row_after_reopen() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();
        tx.commit().unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn scan_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let tx = db.begin();

        let scanned = tx.scan("users", Unbounded, Unbounded, Direction::Ascending);

        assert!(matches!(scanned, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn scan_should_reject_empty_bound() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let tx = db.begin();

        let scanned = tx.scan(
            "users",
            Included(&Record::new()),
            Unbounded,
            Direction::Ascending,
        );

        assert!(matches!(scanned, Err(Error::IndexNotFound(_))));
    }

    #[test]
    fn scan_should_reject_bound_without_index() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let tx = db.begin();
        let bound = Record::new().add_int64("age", 30);

        let scanned = tx.scan("users", Included(&bound), Unbounded, Direction::Ascending);

        assert!(matches!(scanned, Err(Error::IndexNotFound(_))));
    }

    #[test]
    fn scan_should_reject_bounds_on_different_indexes() {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let tx = db.begin();
        let low = build_user_primary_key("a");
        let high = Record::new().add_int64("age", 30);

        let scanned = tx.scan(
            "users",
            Included(&low),
            Included(&high),
            Direction::Ascending,
        );

        assert!(matches!(scanned, Err(Error::IndexNotFound(_))));
    }

    #[test]
    fn scan_should_reject_wrong_type_in_index_bound() {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let tx = db.begin();
        let bound = Record::new().add_bytes("age", b"30");

        let scanned = tx.scan("users", Included(&bound), Unbounded, Direction::Ascending);

        assert!(matches!(scanned, Err(Error::WrongType(column)) if column == "age"));
    }

    #[test]
    fn scan_should_fail_for_index_key_without_row() {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let mut tx = db.begin();
        let table_def = tx.load_table_def("users").unwrap();
        let row_key = table_def.encode_key(&[Value::Bytes(b"b".to_vec())]);
        tx.kv_transaction.remove(&row_key).unwrap();
        let bound = Record::new().add_int64("age", 10);

        let mut scanner = tx
            .scan("users", Included(&bound), Unbounded, Direction::Ascending)
            .unwrap();

        assert!(matches!(scanner.next(), Some(Err(Error::Corrupt))));
    }

    #[test]
    fn scan_should_return_nothing_for_empty_table() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let tx = db.begin();

        let scanner = tx
            .scan("users", Unbounded, Unbounded, Direction::Ascending)
            .unwrap();

        assert!(collect_user_names(scanner).is_empty());
    }

    #[test]
    fn scan_should_return_nothing_when_low_is_above_high() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let tx = db.begin();

        let scanner = tx
            .scan(
                "users",
                Included(&build_user_primary_key("d")),
                Included(&build_user_primary_key("b")),
                Direction::Ascending,
            )
            .unwrap();

        assert!(collect_user_names(scanner).is_empty());
    }

    #[test]
    fn scan_should_return_full_rows() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let tx = db.begin();

        let mut scanner = tx
            .scan(
                "users",
                Included(&build_user_primary_key("c")),
                Unbounded,
                Direction::Ascending,
            )
            .unwrap();

        assert_eq!(scanner.next().unwrap().unwrap(), build_user_row("c", 3));
    }

    #[test]
    fn scan_should_return_all_rows_ascending() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let tx = db.begin();

        let scanner = tx
            .scan("users", Unbounded, Unbounded, Direction::Ascending)
            .unwrap();

        assert_eq!(collect_user_names(scanner), ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn scan_should_return_all_rows_descending() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let tx = db.begin();

        let scanner = tx
            .scan("users", Unbounded, Unbounded, Direction::Descending)
            .unwrap();

        assert_eq!(collect_user_names(scanner), ["e", "d", "c", "b", "a"]);
    }

    #[test]
    fn scan_should_include_low_bound_ascending() {
        assert_eq!(
            scan_five_users(Included("b"), Unbounded, Direction::Ascending),
            ["b", "c", "d", "e"]
        );
    }

    #[test]
    fn scan_should_exclude_low_bound_ascending() {
        assert_eq!(
            scan_five_users(Excluded("b"), Unbounded, Direction::Ascending),
            ["c", "d", "e"]
        );
    }

    #[test]
    fn scan_should_include_high_bound_ascending() {
        assert_eq!(
            scan_five_users(Unbounded, Included("d"), Direction::Ascending),
            ["a", "b", "c", "d"]
        );
    }

    #[test]
    fn scan_should_exclude_high_bound_ascending() {
        assert_eq!(
            scan_five_users(Unbounded, Excluded("d"), Direction::Ascending),
            ["a", "b", "c"]
        );
    }

    #[test]
    fn scan_should_include_low_bound_descending() {
        assert_eq!(
            scan_five_users(Included("b"), Unbounded, Direction::Descending),
            ["e", "d", "c", "b"]
        );
    }

    #[test]
    fn scan_should_exclude_low_bound_descending() {
        assert_eq!(
            scan_five_users(Excluded("b"), Unbounded, Direction::Descending),
            ["e", "d", "c"]
        );
    }

    #[test]
    fn scan_should_include_high_bound_descending() {
        assert_eq!(
            scan_five_users(Unbounded, Included("d"), Direction::Descending),
            ["d", "c", "b", "a"]
        );
    }

    #[test]
    fn scan_should_exclude_high_bound_descending() {
        assert_eq!(
            scan_five_users(Unbounded, Excluded("d"), Direction::Descending),
            ["c", "b", "a"]
        );
    }

    #[test]
    fn scan_should_accept_bounds_missing_from_table() {
        assert_eq!(
            scan_five_users(Included("bb"), Included("dd"), Direction::Ascending),
            ["c", "d"]
        );
    }

    #[test]
    fn scan_should_skip_rows_of_next_table_ascending() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("admins")).unwrap();
        tx.insert("admins", build_user_row("a", 1)).unwrap();

        let scanner = tx
            .scan("users", Unbounded, Unbounded, Direction::Ascending)
            .unwrap();

        assert_eq!(collect_user_names(scanner), ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn scan_should_skip_rows_of_previous_table_descending() {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let mut tx = db.begin();
        tx.create_table(build_users_table_def("admins")).unwrap();
        tx.insert("admins", build_user_row("z", 1)).unwrap();

        let scanner = tx
            .scan("admins", Unbounded, Unbounded, Direction::Descending)
            .unwrap();

        assert_eq!(collect_user_names(scanner), ["z"]);
    }

    #[test]
    fn scan_should_order_int64_primary_keys_by_value() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();
        let mut tx = db.begin();
        let columns = vec![Column::new("id", ValueType::Int64)];
        tx.create_table(TableDef::new("ids", columns, 1).unwrap())
            .unwrap();

        for id in [256, -1, 1, i64::MIN, 0, i64::MAX, -256] {
            tx.insert("ids", Record::new().add_int64("id", id)).unwrap();
        }

        let ids: Vec<Value> = tx
            .scan("ids", Unbounded, Unbounded, Direction::Ascending)
            .unwrap()
            .map(|row| row.unwrap().get("id").unwrap().clone())
            .collect();

        let expected = [i64::MIN, -256, -1, 0, 1, 256, i64::MAX].map(Value::Int64);
        assert_eq!(ids, expected);
    }

    #[test]
    fn scan_should_return_full_rows_through_index() {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let tx = db.begin();
        let bound = Record::new().add_int64("age", 10);

        let rows: Vec<Record> = tx
            .scan(
                "users",
                Included(&bound),
                Included(&bound),
                Direction::Ascending,
            )
            .unwrap()
            .map(Result::unwrap)
            .collect();

        assert_eq!(rows, [build_user_row("b", 10)]);
    }

    #[test]
    fn scan_should_order_rows_by_index_ascending() {
        assert_eq!(
            scan_five_indexed_users(Included(0), Unbounded, Direction::Ascending),
            ["b", "a", "d", "c", "e"]
        );
    }

    #[test]
    fn scan_should_order_rows_by_index_descending() {
        assert_eq!(
            scan_five_indexed_users(Included(0), Unbounded, Direction::Descending),
            ["e", "c", "d", "a", "b"]
        );
    }

    #[test]
    fn scan_should_include_low_index_bound_ascending() {
        assert_eq!(
            scan_five_indexed_users(Included(20), Unbounded, Direction::Ascending),
            ["a", "d", "c", "e"]
        );
    }

    #[test]
    fn scan_should_exclude_low_index_bound_ascending() {
        assert_eq!(
            scan_five_indexed_users(Excluded(20), Unbounded, Direction::Ascending),
            ["c", "e"]
        );
    }

    #[test]
    fn scan_should_include_high_index_bound_ascending() {
        assert_eq!(
            scan_five_indexed_users(Unbounded, Included(20), Direction::Ascending),
            ["b", "a", "d"]
        );
    }

    #[test]
    fn scan_should_exclude_high_index_bound_ascending() {
        assert_eq!(
            scan_five_indexed_users(Unbounded, Excluded(20), Direction::Ascending),
            ["b"]
        );
    }

    #[test]
    fn scan_should_include_low_index_bound_descending() {
        assert_eq!(
            scan_five_indexed_users(Included(20), Unbounded, Direction::Descending),
            ["e", "c", "d", "a"]
        );
    }

    #[test]
    fn scan_should_exclude_low_index_bound_descending() {
        assert_eq!(
            scan_five_indexed_users(Excluded(20), Unbounded, Direction::Descending),
            ["e", "c"]
        );
    }

    #[test]
    fn scan_should_include_high_index_bound_descending() {
        assert_eq!(
            scan_five_indexed_users(Unbounded, Included(20), Direction::Descending),
            ["d", "a", "b"]
        );
    }

    #[test]
    fn scan_should_exclude_high_index_bound_descending() {
        assert_eq!(
            scan_five_indexed_users(Unbounded, Excluded(20), Direction::Descending),
            ["b"]
        );
    }

    #[test]
    fn scan_should_return_rows_with_equal_index_values() {
        assert_eq!(
            scan_five_indexed_users(Included(30), Included(30), Direction::Ascending),
            ["c", "e"]
        );
    }
    #[test]
    fn update_should_skip_missing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let updated = tx.update("users", build_user_row("ana", 30)).unwrap();

        assert!(!updated);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn update_should_skip_index_keys_of_missing_row() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();

        tx.update("users", build_user_row("ana", 30)).unwrap();

        assert!(collect_age_index_keys(&tx).is_empty());
    }

    #[test]
    fn update_should_replace_existing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        let updated = tx.update("users", build_user_row("ana", 31)).unwrap();

        assert!(updated);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 31))
        );
    }

    #[test]
    fn update_should_replace_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.update("users", build_user_row("ana", 31)).unwrap();

        assert_eq!(
            collect_age_index_keys(&tx),
            [build_age_index_key("ana", 31)]
        );
    }

    #[test]
    fn upsert_should_add_missing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();

        let upserted = tx.upsert("users", build_user_row("ana", 30)).unwrap();

        assert!(upserted);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn upsert_should_replace_existing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        let upserted = tx.upsert("users", build_user_row("ana", 31)).unwrap();

        assert!(upserted);
        assert_eq!(
            tx.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 31))
        );
    }

    #[test]
    fn upsert_should_replace_index_keys() {
        let path = temp_path();
        let db = open_database_with_indexed_users(&path);
        let mut tx = db.begin();
        tx.insert("users", build_user_row("ana", 30)).unwrap();

        tx.upsert("users", build_user_row("ana", 31)).unwrap();

        assert_eq!(
            collect_age_index_keys(&tx),
            [build_age_index_key("ana", 31)]
        );
    }

    fn open_database_with_users(path: &Path) -> Database {
        open_database_with_table(path, build_users_table_def("users"), &[])
    }

    fn open_database_with_indexed_users(path: &Path) -> Database {
        open_database_with_table(path, build_indexed_users_table_def("users"), &[])
    }

    fn open_database_with_five_indexed_users(path: &Path) -> Database {
        let users = [("c", 30), ("a", 20), ("e", 30), ("b", 10), ("d", 20)];

        open_database_with_table(path, build_indexed_users_table_def("users"), &users)
    }

    fn open_database_with_five_users(path: &Path) -> Database {
        let users = [("c", 3), ("a", 1), ("e", 5), ("b", 2), ("d", 4)];

        open_database_with_table(path, build_users_table_def("users"), &users)
    }

    fn open_database_with_table(
        path: &Path,
        table_def: TableDef,
        users: &[(&str, i64)],
    ) -> Database {
        let db = Database::open(path).unwrap();
        let mut tx = db.begin();

        tx.create_table(table_def).unwrap();

        for &(name, age) in users {
            tx.insert("users", build_user_row(name, age)).unwrap();
        }

        tx.commit().unwrap();
        db
    }

    fn scan_five_users(low: Bound<&str>, high: Bound<&str>, direction: Direction) -> Vec<String> {
        let path = temp_path();
        let db = open_database_with_five_users(&path);
        let tx = db.begin();
        let low_primary_key = low.map(build_user_primary_key);
        let high_primary_key = high.map(build_user_primary_key);

        let scanner = tx
            .scan(
                "users",
                low_primary_key.as_ref(),
                high_primary_key.as_ref(),
                direction,
            )
            .unwrap();

        collect_user_names(scanner)
    }

    fn scan_five_indexed_users(
        low: Bound<i64>,
        high: Bound<i64>,
        direction: Direction,
    ) -> Vec<String> {
        let path = temp_path();
        let db = open_database_with_five_indexed_users(&path);
        let tx = db.begin();
        let low_bound = low.map(|age| Record::new().add_int64("age", age));
        let high_bound = high.map(|age| Record::new().add_int64("age", age));

        let scanner = tx
            .scan("users", low_bound.as_ref(), high_bound.as_ref(), direction)
            .unwrap();

        collect_user_names(scanner)
    }

    fn scan_user_names_by_age(tx: &DatabaseTransaction, age: i64) -> Vec<String> {
        let age_bound = Record::new().add_int64("age", age);

        let scanner = tx
            .scan(
                "users",
                Bound::Included(&age_bound),
                Bound::Included(&age_bound),
                Direction::Ascending,
            )
            .unwrap();

        collect_user_names(scanner)
    }

    fn collect_user_names(scanner: Scanner) -> Vec<String> {
        scanner
            .map(|row| match row.unwrap().get("name") {
                Some(Value::Bytes(name)) => String::from_utf8(name.clone()).unwrap(),
                _ => panic!("user rows have a name"),
            })
            .collect()
    }

    fn build_users_table_def(name: &str) -> TableDef {
        let columns = vec![
            Column::new("name", ValueType::Bytes),
            Column::new("age", ValueType::Int64),
        ];

        TableDef::new(name, columns, 1).unwrap()
    }

    fn build_indexed_users_table_def(name: &str) -> TableDef {
        build_users_table_def(name).add_index(&["age"]).unwrap()
    }

    fn build_age_index_key(name: &str, age: i64) -> Vec<u8> {
        let table_def = build_indexed_users_table_def("users").with_prefix(FIRST_USER_PREFIX);
        let row_values = [Value::Bytes(name.as_bytes().to_vec()), Value::Int64(age)];

        table_def.encode_index_keys(&row_values).remove(0)
    }

    fn collect_age_index_keys(tx: &DatabaseTransaction) -> Vec<Vec<u8>> {
        let index_prefix = (FIRST_USER_PREFIX + 1).to_be_bytes();
        let cursor = tx
            .kv_transaction
            .seek(&index_prefix, Comparison::GreaterEqual)
            .unwrap();

        cursor
            .map(|entry| entry.unwrap().0)
            .take_while(|key| key.starts_with(&index_prefix))
            .map(<[u8]>::to_vec)
            .collect()
    }

    fn build_user_row(name: &str, age: i64) -> Record {
        build_user_primary_key(name).add_int64("age", age)
    }

    fn build_user_primary_key(name: &str) -> Record {
        Record::new().add_bytes("name", name.as_bytes())
    }
}
