use std::path::Path;

use crate::btree::UpdateMode;
use crate::error::{Error, Result};
use crate::kv::Kv;
use crate::table::{Column, Record, TableDef, Value, ValueType};

const META_PREFIX: u32 = 1;
const SCHEMA_PREFIX: u32 = 2;
const FIRST_USER_PREFIX: u32 = 1000;

const NEXT_PREFIX_KEY: &[u8] = b"next_prefix";

pub struct Database {
    kv: Kv,
}

impl Database {
    pub fn open(path: impl AsRef<Path>) -> Result<Database> {
        Ok(Database {
            kv: Kv::open(path)?,
        })
    }

    pub fn create_table(&mut self, table_def: TableDef) -> Result<()> {
        if table_def.name().starts_with('@') {
            return Err(Error::InvalidSchema(format!(
                "table names starting with @ are reserved: {}",
                table_def.name()
            )));
        }

        if self.find_table_def(table_def.name())?.is_some() {
            return Err(Error::TableExists(table_def.name().to_string()));
        }

        let prefix = self.read_next_prefix()?;
        let table_def = table_def.with_prefix(prefix);
        let counter_row = Record::new()
            .add_bytes("key", NEXT_PREFIX_KEY)
            .add_bytes("val", &(prefix + 1).to_le_bytes());
        let schema_row = Record::new()
            .add_bytes("name", table_def.name().as_bytes())
            .add_bytes(
                "def",
                &serde_json::to_vec(&table_def).expect("table definitions serialize"),
            );

        write_row(
            &mut self.kv,
            &build_meta_table_def(),
            counter_row,
            UpdateMode::Upsert,
        )?;
        write_row(
            &mut self.kv,
            &build_schema_table_def(),
            schema_row,
            UpdateMode::InsertOnly,
        )?;
        Ok(())
    }

    pub fn get(&self, table: &str, primary_key: &Record) -> Result<Option<Record>> {
        read_row(&self.kv, &self.load_table_def(table)?, primary_key)
    }

    pub fn insert(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(&mut self.kv, &table_def, row, UpdateMode::InsertOnly)
    }

    pub fn update(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(&mut self.kv, &table_def, row, UpdateMode::UpdateOnly)
    }

    pub fn upsert(&mut self, table: &str, row: Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;

        write_row(&mut self.kv, &table_def, row, UpdateMode::Upsert)
    }

    pub fn delete(&mut self, table: &str, primary_key: &Record) -> Result<bool> {
        let table_def = self.load_table_def(table)?;
        let primary_key_values = table_def.extract_primary_key_values(primary_key)?;

        self.kv.remove(&table_def.encode_key(&primary_key_values))
    }

    fn load_table_def(&self, name: &str) -> Result<TableDef> {
        self.find_table_def(name)?
            .ok_or_else(|| Error::TableNotFound(name.to_string()))
    }

    fn find_table_def(&self, name: &str) -> Result<Option<TableDef>> {
        let primary_key = Record::new().add_bytes("name", name.as_bytes());

        let Some(schema_row) = read_row(&self.kv, &build_schema_table_def(), &primary_key)? else {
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

        let Some(counter_row) = read_row(&self.kv, &build_meta_table_def(), &primary_key)? else {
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

fn read_row(kv: &Kv, table_def: &TableDef, primary_key: &Record) -> Result<Option<Record>> {
    let primary_key_values = table_def.extract_primary_key_values(primary_key)?;

    let Some(encoded) = kv.get(&table_def.encode_key(&primary_key_values))? else {
        return Ok(None);
    };

    table_def.decode_row(primary_key_values, encoded).map(Some)
}

fn write_row(kv: &mut Kv, table_def: &TableDef, row: Record, mode: UpdateMode) -> Result<bool> {
    let (key, encoded) = table_def.encode_row(&table_def.extract_row_values(&row)?);

    kv.insert(&key, &encoded, mode)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::temp_path;

    #[test]
    fn create_table_should_reject_reserved_name() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();

        let created = db.create_table(build_users_table_def("@users"));

        assert!(matches!(created, Err(Error::InvalidSchema(_))));
    }

    #[test]
    fn create_table_should_reject_existing_table() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();
        db.create_table(build_users_table_def("users")).unwrap();

        let created = db.create_table(build_users_table_def("users"));

        assert!(matches!(created, Err(Error::TableExists(table)) if table == "users"));
    }

    #[test]
    fn create_table_should_start_prefixes_at_first_user_prefix() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();

        db.create_table(build_users_table_def("users")).unwrap();

        assert_eq!(
            db.load_table_def("users").unwrap().prefix(),
            FIRST_USER_PREFIX
        );
    }

    #[test]
    fn create_table_should_give_each_table_its_own_prefix() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();

        db.create_table(build_users_table_def("users")).unwrap();
        db.create_table(build_users_table_def("admins")).unwrap();

        assert_eq!(
            db.load_table_def("admins").unwrap().prefix(),
            FIRST_USER_PREFIX + 1
        );
    }

    #[test]
    fn create_table_should_keep_rows_of_tables_apart() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();
        db.create_table(build_users_table_def("users")).unwrap();
        db.create_table(build_users_table_def("admins")).unwrap();

        db.insert("users", build_user_row("ana", 30)).unwrap();

        assert_eq!(
            db.get("admins", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn create_table_should_keep_schema_after_reopen() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();
        db.create_table(build_users_table_def("users")).unwrap();
        drop(db);
        let mut db = Database::open(&path).unwrap();

        let inserted = db.insert("users", build_user_row("ana", 30)).unwrap();

        assert!(inserted);
    }

    #[test]
    fn delete_should_fail_for_unknown_table() {
        let path = temp_path();
        let mut db = Database::open(&path).unwrap();

        let deleted = db.delete("users", &build_user_primary_key("ana"));

        assert!(matches!(deleted, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn delete_should_return_false_for_missing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);

        let deleted = db.delete("users", &build_user_primary_key("ana")).unwrap();

        assert!(!deleted);
    }

    #[test]
    fn delete_should_remove_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();

        let deleted = db.delete("users", &build_user_primary_key("ana")).unwrap();

        assert!(deleted);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn get_should_fail_for_unknown_table() {
        let path = temp_path();
        let db = Database::open(&path).unwrap();

        let found = db.get("users", &build_user_primary_key("ana"));

        assert!(matches!(found, Err(Error::TableNotFound(table)) if table == "users"));
    }

    #[test]
    fn get_should_reject_columns_outside_primary_key() {
        let path = temp_path();
        let db = open_database_with_users(&path);

        let found = db.get("users", &build_user_row("ana", 30));

        assert!(matches!(found, Err(Error::ExtraColumn(column)) if column == "age"));
    }

    #[test]
    fn get_should_return_none_for_missing_row() {
        let path = temp_path();
        let db = open_database_with_users(&path);

        let found = db.get("users", &build_user_primary_key("ana")).unwrap();

        assert_eq!(found, None);
    }

    #[test]
    fn get_should_return_full_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();

        let found = db.get("users", &build_user_primary_key("ana")).unwrap();

        assert_eq!(found, Some(build_user_row("ana", 30)));
    }

    #[test]
    fn insert_should_reject_incomplete_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);

        let inserted = db.insert("users", build_user_primary_key("ana"));

        assert!(matches!(inserted, Err(Error::MissingColumn(column)) if column == "age"));
    }

    #[test]
    fn insert_should_skip_existing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();

        let inserted = db.insert("users", build_user_row("ana", 31)).unwrap();

        assert!(!inserted);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn insert_should_add_new_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);

        let inserted = db.insert("users", build_user_row("ana", 30)).unwrap();

        assert!(inserted);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn insert_should_keep_row_after_reopen() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();
        drop(db);

        let db = Database::open(&path).unwrap();

        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn update_should_skip_missing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);

        let updated = db.update("users", build_user_row("ana", 30)).unwrap();

        assert!(!updated);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            None
        );
    }

    #[test]
    fn update_should_replace_existing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();

        let updated = db.update("users", build_user_row("ana", 31)).unwrap();

        assert!(updated);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 31))
        );
    }

    #[test]
    fn upsert_should_add_missing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);

        let upserted = db.upsert("users", build_user_row("ana", 30)).unwrap();

        assert!(upserted);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 30))
        );
    }

    #[test]
    fn upsert_should_replace_existing_row() {
        let path = temp_path();
        let mut db = open_database_with_users(&path);
        db.insert("users", build_user_row("ana", 30)).unwrap();

        let upserted = db.upsert("users", build_user_row("ana", 31)).unwrap();

        assert!(upserted);
        assert_eq!(
            db.get("users", &build_user_primary_key("ana")).unwrap(),
            Some(build_user_row("ana", 31))
        );
    }

    fn open_database_with_users(path: &Path) -> Database {
        let mut db = Database::open(path).unwrap();

        db.create_table(build_users_table_def("users")).unwrap();
        db
    }

    fn build_users_table_def(name: &str) -> TableDef {
        let columns = vec![
            Column::new("name", ValueType::Bytes),
            Column::new("age", ValueType::Int64),
        ];

        TableDef::new(name, columns, 1).unwrap()
    }

    fn build_user_row(name: &str, age: i64) -> Record {
        build_user_primary_key(name).add_int64("age", age)
    }

    fn build_user_primary_key(name: &str) -> Record {
        Record::new().add_bytes("name", name.as_bytes())
    }
}
