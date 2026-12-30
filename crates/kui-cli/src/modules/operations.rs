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
    let mut statements = SQL.split(';');
    let schema = statements.next().unwrap();
    let insert = statements.next().unwrap();
    ops.set("schema", schema)?;
    ops.set("insert", insert)?;
    ops.set("lookup", statements.next().unwrap())?;

    // The synchronous collection handler cannot yield to kui.sqlite. This
    // opt-in journal is its entire state, replayed in commit order at startup.
    // The launcher owns the path. No path or SQL supplied by the peer.
    if let Some(path) = std::env::var_os("KUI_DEMO_JOURNAL") {
        let db = Connection::open(path).map_err(Error::external)?;
        db.execute_batch(schema).map_err(Error::external)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS journal_epoch(id TEXT PRIMARY KEY);
            INSERT INTO journal_epoch SELECT lower(hex(randomblob(16))) WHERE NOT EXISTS (SELECT 1 FROM journal_epoch);").map_err(Error::external)?;
        let epoch: String = db
            .query_row("SELECT id FROM journal_epoch", [], |r| r.get(0))
            .map_err(Error::external)?;
        ops.set("epoch", epoch)?;
        let events = lua.create_table()?;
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
                events.push(event)?;
            }
        }
        ops.set("events", events)?;
        type Event = (String, String, String, String, String);
        ops.set(
            "append",
            lua.create_function(move |_, (scope, actor, op, intent, receipt): Event| {
                db.execute(
                    insert,
                    named_params! {
                        ":scope": scope, ":actor": actor, ":op": op,
                        ":intent": intent, ":receipt": receipt
                    },
                )
                .map_err(Error::external)?;
                Ok(())
            })?,
        )?;
    }
    kui.set("operations", ops)
}
