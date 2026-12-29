use chrono::NaiveDate;
use quant_core::screener::{ScreenDraft, ScreenPlan};
use rusqlite::{OptionalExtension, Result, Row, params};

use super::{Store, invalid, parsed};

const SELECT: &str =
    "SELECT id, as_of, request, model, status, plan, error, saved FROM screen_drafts";

fn draft(row: &Row<'_>) -> Result<ScreenDraft> {
    Ok(ScreenDraft {
        id: row.get(0)?,
        as_of: parsed(1, &row.get::<_, String>(1)?)?,
        request: row.get(2)?,
        model: row.get(3)?,
        status: row.get(4)?,
        plan: row
            .get::<_, Option<String>>(5)?
            .map(|value| serde_json::from_str(&value).map_err(|error| invalid(5, error)))
            .transpose()?,
        error: row.get(6)?,
        saved: row.get(7)?,
    })
}

impl Store {
    pub(crate) fn start_screen_draft(
        &self,
        date: NaiveDate,
        request: &str,
        model: &str,
    ) -> Result<ScreenDraft> {
        let db = self.lock();
        db.execute(
            "INSERT INTO screen_drafts(as_of,request,model,status) VALUES(?1,?2,?3,'running')",
            params![date.to_string(), request, model],
        )?;
        db.query_row(
            &format!("{SELECT} WHERE id=?1"),
            [db.last_insert_rowid()],
            draft,
        )
    }

    pub(crate) fn finish_screen_draft(
        &self,
        id: i64,
        outcome: Result<ScreenPlan, String>,
    ) -> Result<()> {
        let (status, plan, error) = match outcome {
            Ok(plan) => (
                "done",
                Some(serde_json::to_string(&plan).expect("valid plan")),
                None,
            ),
            Err(error) => ("failed", None, Some(error)),
        };
        self.lock().execute("UPDATE screen_drafts SET status=?2, plan=?3, error=?4 WHERE id=?1 AND status='running'",
            params![id,status,plan,error])?;
        Ok(())
    }

    pub(crate) fn screen_draft(&self, id: i64) -> Result<Option<ScreenDraft>> {
        self.lock()
            .query_row(&format!("{SELECT} WHERE id=?1"), [id], draft)
            .optional()
    }

    pub(crate) fn save_screen_draft(&self, id: i64, saved: bool) -> Result<Option<ScreenDraft>> {
        let db = self.lock();
        if db.execute(
            "UPDATE screen_drafts SET saved=?2 WHERE id=?1 AND status='done'",
            params![id, saved],
        )? == 0
        {
            return Ok(None);
        }
        db.query_row(&format!("{SELECT} WHERE id=?1"), [id], draft)
            .map(Some)
    }

    pub(crate) fn saved_screens(&self) -> Result<Vec<ScreenDraft>> {
        self.lock()
            .prepare(&format!("{SELECT} WHERE saved=1 ORDER BY id DESC"))?
            .query_map([], draft)?
            .collect()
    }
}
