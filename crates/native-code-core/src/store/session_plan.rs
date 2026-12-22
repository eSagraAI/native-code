//! Per-session plan metadata. The checklist items themselves are real `todos`
//! rows linked to the session and tagged `session-plan`, so they stay visible
//! and editable in the To-dos board; this table only stores the plan title,
//! explanation, section grouping and display order.
use super::Store;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SessionPlanMeta {
    pub title: String,
    pub explanation: String,
    #[serde(default)]
    pub sections: HashMap<String, String>,
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub updated_at: u64,
}

impl Store {
    fn plans_readable(&self) -> Result<bool, String> {
        super::shared::has_table(&self.conn, "session_plans")
    }

    fn plans_writable(&self) -> Result<(), String> {
        self.todos_writable_for_plan()
    }

    pub fn session_plan_meta(&self, session_id: i64) -> Result<Option<SessionPlanMeta>, String> {
        if !self.plans_readable()? {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT title,explanation,sections_json,order_json,updated_at FROM session_plans WHERE session_id=?1",
                params![session_id],
                |row| {
                    let sections_json: String = row.get(2)?;
                    let order_json: String = row.get(3)?;
                    let updated_at: i64 = row.get(4)?;
                    Ok(SessionPlanMeta {
                        title: row.get(0)?,
                        explanation: row.get(1)?,
                        sections: serde_json::from_str(&sections_json).unwrap_or_default(),
                        order: serde_json::from_str(&order_json).unwrap_or_default(),
                        updated_at: updated_at.max(0) as u64,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn save_session_plan_meta(
        &self,
        session_id: i64,
        meta: &SessionPlanMeta,
    ) -> Result<(), String> {
        self.plans_writable()?;
        let sections_json = serde_json::to_string(&meta.sections).map_err(|e| e.to_string())?;
        let order_json = serde_json::to_string(&meta.order).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO session_plans(session_id,title,explanation,sections_json,order_json,updated_at)
                 VALUES(?1,?2,?3,?4,?5,?6)
                 ON CONFLICT(session_id) DO UPDATE SET
                   title=excluded.title, explanation=excluded.explanation,
                   sections_json=excluded.sections_json, order_json=excluded.order_json,
                   updated_at=excluded.updated_at",
                params![
                    session_id,
                    meta.title,
                    meta.explanation,
                    sections_json,
                    order_json,
                    meta.updated_at.min(i64::MAX as u64) as i64,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_session_plan_meta(&self, session_id: i64) -> Result<(), String> {
        if !self.plans_readable()? {
            return Ok(());
        }
        self.plans_writable()?;
        self.conn
            .execute(
                "DELETE FROM session_plans WHERE session_id=?1",
                params![session_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
