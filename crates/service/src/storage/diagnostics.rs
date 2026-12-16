use super::{Store, failure};
use pivor_core::*;
use rusqlite::{OptionalExtension, params};

impl Store {
    pub async fn save_mcp_evidence<T: serde::Serialize>(
        &self,
        kind: &str,
        client_id: Option<CliId>,
        config_key: &str,
        value: &T,
    ) -> Result<(), ApiError> {
        let kind = kind.to_owned();
        let identity = serde_json::to_string(&client_id).map_err(failure)?;
        let config_key = config_key.to_owned();
        let data = serde_json::to_string(value).map_err(failure)?;
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO mcp_evidence(kind,identity,config_key,data) VALUES(?1,?2,?3,?4) ON CONFLICT(kind,identity) DO UPDATE SET config_key=excluded.config_key,data=excluded.data",
                params![kind, identity, config_key, data],
            ).map_err(failure)?;
            Ok(())
        }).await
    }

    pub async fn connection_history(&self) -> Result<Vec<McpConnectionRecord>, ApiError> {
        self.run(|connection| {
            let mut statement = connection.prepare("SELECT data FROM mcp_evidence WHERE kind='connection' ORDER BY json_extract(data,'$.connected_at') DESC").map_err(failure)?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0)).map_err(failure)?;
            rows.map(|row| serde_json::from_str(&row.map_err(failure)?).map_err(failure)).collect()
        }).await
    }

    pub async fn mcp_diagnostics(
        &self,
        client_id: CliId,
        config_key: Option<String>,
    ) -> Result<McpDiagnostics, ApiError> {
        self.run(move |connection| {
            let identity = serde_json::to_string(&Some(client_id)).map_err(failure)?;
            let mut diagnostics = McpDiagnostics::default();
            if let Some(config_key) = config_key {
                let mut statement = connection.prepare("SELECT kind,data FROM mcp_evidence WHERE identity=?1 AND config_key=?2").map_err(failure)?;
                let rows = statement.query_map(params![identity, config_key], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))).map_err(failure)?;
                for row in rows {
                    let (kind, data) = row.map_err(failure)?;
                    match kind.as_str() {
                        crate::diagnostics::PROTOCOL_EVIDENCE => diagnostics.protocol = Some(serde_json::from_str(&data).map_err(failure)?),
                        "connection" => diagnostics.connection = Some(serde_json::from_str(&data).map_err(failure)?),
                        _ => {}
                    }
                }
            }
            let task: Option<String> = connection.query_row(
                "SELECT data FROM tasks WHERE json_extract(data,'$.cli_id')=json_extract(?1,'$') AND json_extract(data,'$.state') IN ('succeeded','failed','cancelled','interrupted') ORDER BY json_extract(data,'$.updated_at') DESC,rowid DESC LIMIT 1",
                [serde_json::to_string(&client_id).map_err(failure)?],
                |row| row.get(0),
            ).optional().map_err(failure)?;
            if let Some(data) = task {
                let task: TaskRecord = serde_json::from_str(&data).map_err(failure)?;
                diagnostics.task = Some(TaskVerification { task_id: task.id, state: task.state, finished_at: task.updated_at, error: task.error });
            }
            Ok(diagnostics)
        }).await
    }
}
