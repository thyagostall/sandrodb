# SandroDB

A small relational database server written from scratch in Rust, to learn how databases work.
Much of the underlying architecture came from [Build Your Own Database From Scratch](https://build-your-own.org/database/), by James Smith.

## Running

Needs Linux and Rust 1.89 or newer.

```sh
cargo run --release
psql -h 127.0.0.1   # in another terminal
```

Data is stored in `sandrodb.db`, in the current directory.

## Example

```sql
CREATE TABLE users (name TEXT PRIMARY KEY, age BIGINT);
INSERT INTO users VALUES ('ana', 30);
SELECT name, age FROM users WHERE age > 18;
```

```
 name | age
------+-----
 ana  |  30
(1 row)
```

PostgreSQL drivers can connect too, like `psycopg2` in Python:

```python
import psycopg2

connection = psycopg2.connect(host="127.0.0.1", user="ana", dbname="sandrodb")
cursor = connection.cursor()

cursor.execute("SELECT age FROM users WHERE name = %s", ("ana",))
print(cursor.fetchone())  # (30,)
```

## Supported SQL

### Definition (DDL)

- **Tables:** `CREATE TABLE` and `DROP TABLE`. Every table needs a primary key, which can span several columns. They must be the first columns of the table.
- **Indexes:** `CREATE INDEX ON users (age)`.
- **Column types:**
  - `TEXT`: UTF-8 with no collation, compared byte by byte.
  - `BIGINT`: 64-bit signed integer.

### Manipulation (DML)

- **Queries:** `SELECT` on one table, with `WHERE`, `LIMIT`, `OFFSET` and `AS`. Rows come in primary key order, or in index order when an index is used.
- **Changes:** `INSERT`, `UPDATE` and `DELETE`, all with one or more rows. `UPDATE` can't change the primary key.
- **Expressions:** `=`, `<>`, `<`, `<=`, `>`, `>=`, `+`, `-`, `*`, `/`, `AND`, `OR` and `NOT`.

### Transactions

- `BEGIN`, `COMMIT` and `ROLLBACK`.

## Limits

This is a toy project for study, not intended for production workloads. Some known limitations:

- No login or encryption
- No prepared statements
- Anything not in Supported SQL fails with an error
- No `NULL`: every column needs a value
- A primary key can have up to 1000 bytes
- The other columns of a row can have up to 3000 bytes in total
- A query's whole result is held in memory before it's sent
- Only one SandroDB can use a file at a time, and nothing checks this yet

## Architecture

A query goes through these layers, from the network down to the file:

| Layer | Description |
| --- | --- |
| Server | Accepts connections and translates results to and from PostgreSQL's format, using the [pgwire](https://github.com/sunng87/pgwire) library |
| Session | Keeps an open transaction for each connection. The user can choose to use `BEGIN` and `COMMIT`/`ROLLBACK`, or we wrap individual instructions into a transaction inside the database |
| Parser | Turns the SQL into a statement, using the [sqlparser](https://github.com/apache/datafusion-sqlparser-rs) library |
| Planner | Chooses which index to use, based on the `WHERE` conditions |
| Metadata | Keeps the table definitions and an internal counter in two tables of its own, `@table` and `@meta` |
| Key-value store | Implements the underlying key-value storage, manages snapshots and detects conflicts |
| B+tree | Regular B+tree where the internal nodes hold keys and pointers to child nodes, and the leaves contain the values. The whole database is stored in a single, very large tree |
| Pager | Reads and writes the pages in the file, and recycles the ones no longer in use |

Other relational databases (e.g., CockroachDB, TiDB) are also built on top of a key-value store, which is the storage engine. It handles transactions and crash recovery without knowing what a table is.

Most pages are changed via copy-on-write, so that makes crash recovery and rollbacks work mostly out of the box.

We implement optimistic locking, and conflict detection is done through read and write-sets on commit.

## Tests

```sh
cargo test
```
