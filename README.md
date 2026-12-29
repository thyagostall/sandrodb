# SandroDB

A small relational database written from scratch in Rust, to learn how databases work.
It is a server that follows the PostgreSQL protocol using [pgwire](https://github.com/sunng87/pgwire), so `psql` can connect to it.

## Example

```sql
CREATE TABLE users (name TEXT PRIMARY KEY, age BIGINT);
INSERT INTO users VALUES ('ana', 30);
SELECT name, age FROM users WHERE age > 18;
```

## Running

```sh
cargo run
psql -h 127.0.0.1   # in another terminal
```

Data is stored in `sandrodb.db`, in the current directory.

## Supported SQL

- **Tables:** `CREATE TABLE`, `DROP TABLE` and `CREATE INDEX`. Every table needs a primary key, which can span several columns
- **Column types:** `TEXT` and `BIGINT`
- **Queries:** `SELECT` on one table, with `WHERE`, `LIMIT`, `OFFSET` and `AS`
- **Changes:** `INSERT` with one or more rows, `UPDATE` and `DELETE`
- **Expressions:** `=`, `<>`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, `AND`, `OR` and `NOT`
- **Transactions:** `BEGIN`, `COMMIT` and `ROLLBACK`

## Architecture

A query goes through these layers, from the network down to the file:

| Layer | Description |
| --- | --- |
| Server | Accepts connections and translates results to and from PostgreSQL's format |
| Session | Keeps an open transaction for each connection. The user can choose to use `BEGIN` and `COMMIT`/`ROLLBACK`, or we wrap individual instructions into a transaction inside the database |
| Parser | Turns the SQL into a statement, using the [sqlparser](https://github.com/apache/datafusion-sqlparser-rs) library |
| Planner | Chooses which index to use, based on the `WHERE` conditions |
| Tables | Definitions are stored in a `@table` table and under the hood tables are implemented using a lower-level key-value-like storage |
| Key-value store | Implements the underlying key-value storage, manages snapshots and detects conflicts |
| B+tree | Regular B+tree where the internal nodes hold keys and pointers to child nodes, and the leaves contain the values. The whole database is stored in a single, very large tree |
| Pager | Reads and writes the pages in the file |

Tables are built on top of a key-value store. Each row is one entry, with the primary key as the key and the other columns as the value:

```
users: name = 'ana', age = 30    →    (users, 'ana') → (30)
index on age                     →    (users_age, 30, 'ana') → ()
```

This is how relational databases are usually built: the key-value store is the storage engine. It handles transactions and crash recovery without knowing what a table is.

Most pages are changed via copy-on-write, so that makes crash recovery and rollbacks work mostly out of the box.

We implement optimistic locking, and conflict detection is done through read and write-sets on commit.

## Tests

```sh
cargo test
```

Started from [Build Your Own Database From Scratch](https://build-your-own.org/database/), by James Smith.
