use super::{Store, invalid};
use quant_core::watch::{Book, Edit};
use rusqlite::{Connection, OptionalExtension, Result, params};

fn read(db: &Connection) -> Result<Book> {
    let symbols = db
        .prepare("SELECT symbol FROM watchlist ORDER BY position")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>>>()?;
    let json: Option<String> = db
        .query_row(
            "SELECT value FROM meta WHERE key='watch_groups'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let groups =
        serde_json::from_str(json.as_deref().unwrap_or("{}")).map_err(|error| invalid(0, error))?;
    Ok(Book { symbols, groups })
}

fn save_groups(db: &Connection, book: &Book) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO meta(key,value) VALUES('watch_groups',?1)",
        [serde_json::to_string(&book.groups).expect("groups")],
    )?;
    Ok(())
}

pub(super) fn prune(db: &Connection) -> Result<()> {
    let mut book = read(db)?;
    for members in book.groups.values_mut() {
        members.retain(|item| book.symbols.contains(item));
    }
    save_groups(db, &book)
}

impl Store {
    pub(crate) fn watch_book(&self) -> Result<Book> {
        read(&self.lock())
    }
    pub(crate) fn edit_groups(&self, edit: Edit, max: usize) -> Result<Result<Book, String>> {
        let mut db = self.lock();
        let tx = db.transaction()?;
        let mut book = read(&tx)?;
        let before = book.symbols.clone();
        if let Err(error) = book.edit(edit, max) {
            return Ok(Err(error));
        }
        if book.symbols.len() < before.len() {
            for symbol in before
                .iter()
                .filter(|symbol| !book.symbols.contains(symbol))
            {
                tx.execute("DELETE FROM watchlist WHERE symbol = ?1", [symbol])?;
            }
        } else if book.symbols.len() > before.len() {
            let start: i64 = tx.query_row(
                "SELECT coalesce(max(position)+1,0) FROM watchlist",
                [],
                |row| row.get(0),
            )?;
            for (position, symbol) in book.symbols.iter().skip(before.len()).enumerate() {
                tx.execute(
                    "INSERT INTO watchlist(symbol,position) VALUES(?1,?2)",
                    params![symbol, start + position as i64],
                )?;
            }
        }
        save_groups(&tx, &book)?;
        tx.commit()?;
        Ok(Ok(book))
    }
}
