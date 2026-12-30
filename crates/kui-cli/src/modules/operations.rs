//! Loopback prototype. One operation key across collections, reducer packs and
//! host actions. The caller chooses the scope and owns the meaning of the result.
use mlua::{Error, Lua, Table};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{Connection, named_params};

pub(crate) fn id() -> std::io::Result<String> {
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| std::io::Error::other("operation ID unavailable"))?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

const SQL: &str = include_str!("operations.sql");

pub(super) fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let ops = lua.create_table()?;
    ops.set(
        "id",
        lua.create_function(|_, ()| id().map_err(Error::external))?,
    )?;
    if std::env::var_os("KUI_CONFIRM_RELAY").is_some() {
        let path = std::path::PathBuf::from(
            std::env::var_os("KUI_DEMO_HISTORY")
                .ok_or_else(|| Error::runtime("missing history for confirmed publication"))?,
        );
        ops.set(
            "publish",
            lua.create_function(move |lua, ()| {
                let path = path.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = crate::remote::document::confirm_publication(&path);
                    let _ = tx.send(result);
                });
                lua.create_function(move |_, ()| {
                    use std::sync::mpsc::TryRecvError;
                    match rx.try_recv() {
                        Ok(Ok(())) => Ok(Some(true)),
                        Ok(Err(e)) => {
                            eprintln!("independent publication pending: {e}");
                            Ok(Some(false))
                        }
                        Err(TryRecvError::Empty) => Ok(None),
                        Err(TryRecvError::Disconnected) => Ok(Some(false)),
                    }
                })
            })?,
        )?;
    }
    let mut statements = SQL.split(';');
    let schema = statements.next().unwrap();
    let insert = statements.next().unwrap();
    ops.set("schema", schema)?;
    ops.set("insert", insert)?;
    ops.set("lookup", statements.next().unwrap())?;

    let limit = std::env::var("KUI_RECEIPT_LIMIT")
        .map(|v| v.parse::<u32>().map_err(Error::external))
        .unwrap_or(Ok(64))?;
    let window = include_str!("receipt_window.sql").replace("@LIMIT@", &limit.to_string());
    ops.set("window", window.as_str())?;

    if let Some(path) = std::env::var_os("KUI_DEMO_JOURNAL") {
        let db = Connection::open(&path).map_err(Error::external)?;
        let mut witness = path;
        witness.push(".witness");
        db.execute(
            "ATTACH DATABASE ?1 AS witness",
            [std::path::PathBuf::from(witness).to_string_lossy()],
        )
        .map_err(Error::external)?;
        db.execute_batch(schema).map_err(Error::external)?;
        db.execute_batch("PRAGMA main.journal_mode=DELETE; PRAGMA witness.journal_mode=DELETE;
            CREATE TABLE IF NOT EXISTS journal_epoch(id TEXT PRIMARY KEY);
            INSERT INTO journal_epoch SELECT lower(hex(randomblob(16))) WHERE NOT EXISTS (SELECT 1 FROM journal_epoch);
            CREATE TABLE IF NOT EXISTS collection_rows (
              scope TEXT, item INTEGER, data TEXT NOT NULL, PRIMARY KEY(scope,item)
            );").map_err(Error::external)?;
        let epoch: String = db
            .query_row("SELECT id FROM journal_epoch", [], |r| r.get(0))
            .map_err(Error::external)?;
        ops.set("epoch", epoch)?;
        // An older journal used the receipt table itself as its event log.
        // Let the Lua adapter materialize it before enabling bounded retention.
        let legacy = lua.create_table()?;
        if !db
            .table_exists(None, "receipt_head")
            .map_err(Error::external)?
        {
            let mut stmt = db
                .prepare(
                    "SELECT scope,actor,op,intent,receipt FROM operation_receipts ORDER BY seq",
                )
                .map_err(Error::external)?;
            let mut rows = stmt.query([]).map_err(Error::external)?;
            while let Some(row) = rows.next().map_err(Error::external)? {
                let event = lua.create_table()?;
                for key in ["scope", "actor", "op", "intent", "receipt"] {
                    event.set(key, row.get::<_, String>(key).map_err(Error::external)?)?;
                }
                legacy.push(event)?;
            }
        }
        ops.set("events", legacy)?;
        let db = std::rc::Rc::new(db);
        let init = db.clone();
        ops.set(
            "start",
            lua.create_function(move |lua, ()| {
                init.execute_batch(&window).map_err(Error::external)?;
                let rows = lua.create_table()?;
                let mut stmt = init
                    .prepare("SELECT data FROM collection_rows")
                    .map_err(Error::external)?;
                for data in stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(Error::external)?
                {
                    rows.push(data.map_err(Error::external)?)?;
                }
                Ok(rows)
            })?,
        )?;
        let reader = db.clone();
        ops.set(
            "position",
            lua.create_function(move |_, ()| {
                reader
                    .query_row("SELECT head,floor,rollback FROM receipt_window", [], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, bool>(2)?,
                        ))
                    })
                    .map_err(Error::external)
            })?,
        )?;
        let reader = db.clone();
        let lookup = SQL.split(';').nth(2).unwrap();
        ops.set(
            "find",
            lua.create_function(move |_, (scope, actor, op): (String, String, String)| {
                use rusqlite::OptionalExtension;
                reader
                    .query_row(
                        lookup,
                        named_params! {":scope":scope,":actor":actor,":op":op},
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                    .optional()
                    .map(|v| v.unzip())
                    .map_err(Error::external)
            })?,
        )?;
        type Event = (
            String,
            String,
            String,
            String,
            Option<String>,
            Option<u32>,
            Option<String>,
        );
        ops.set(
            "append",
            lua.create_function(
                move |_, (scope, actor, op, intent, receipt, item, row): Event| {
                    let tx = db.unchecked_transaction().map_err(Error::external)?;
                    if let Some(receipt) = receipt {
                        tx.execute(
                            insert,
                            named_params! {
                              ":scope": scope, ":actor": actor, ":op": op,
                              ":intent": intent, ":receipt": receipt
                            },
                        )
                        .map_err(Error::external)?;
                    }
                    if let Some(data) = row {
                        tx.execute(
                            "INSERT OR REPLACE INTO collection_rows VALUES(?,?,?)",
                            rusqlite::params![scope, item, data],
                        )
                        .map_err(Error::external)?;
                    }
                    tx.commit().map_err(Error::external)
                },
            )?,
        )?;
    }
    kui.set("operations", ops)
}
