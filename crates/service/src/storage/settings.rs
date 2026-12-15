use super::{Store, failure};
use pivor_core::{ApiError, Settings};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

const SETTINGS_VERSION: u32 = 1;
pub(super) fn check_version(connection: &Connection) -> Result<(), ApiError> {
    let version: Option<u32> = connection
        .query_row(
            "SELECT schema_version FROM settings WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(failure)?;
    if version.is_some_and(|version| version != SETTINGS_VERSION) {
        return Err(ApiError::new(
            "unsupported_settings_version",
            "These settings use an unsupported format version",
        ));
    }
    Ok(())
}

impl Store {
    pub async fn settings(&self) -> Result<Settings, ApiError> {
        self.run(|connection| {
            let data: Option<String> = connection
                .query_row("SELECT data FROM settings WHERE id=1", [], |row| row.get(0))
                .optional()
                .map_err(failure)?;
            data.map(|data| parse_settings(&data))
                .unwrap_or_else(|| Ok(Settings::default()))
        })
        .await
    }

    pub async fn save_settings(&self, mut settings: Settings) -> Result<Settings, ApiError> {
        self.run(move |connection| {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(failure)?;
            let current: u32 = transaction
                .query_row(
                    "SELECT COALESCE(json_extract(data, '$.revision'), 0) FROM settings WHERE id=1",
                    [],
                    |row| row.get(0),
                )
                .optional()
                .map_err(failure)?
                .unwrap_or_default();
            if settings.revision != current {
                return Err(ApiError::new(
                    "settings_changed",
                    "Settings changed in another client. Reload the current settings before saving again",
                ));
            }
            settings.revision = current.checked_add(1).ok_or_else(|| failure("The settings revision cannot be incremented"))?;
            transaction.execute(
                "INSERT INTO settings(id,data,schema_version) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET data=excluded.data,schema_version=excluded.schema_version",
                params![serde_json::to_string(&settings).map_err(failure)?, SETTINGS_VERSION],
            ).map_err(failure)?;
            transaction.commit().map_err(failure)?;
            Ok(settings)
        }).await
    }
}

fn parse_settings(data: &str) -> Result<Settings, ApiError> {
    let mut value: serde_json::Value = serde_json::from_str(data).map_err(failure)?;
    if let Some(object) = value.as_object_mut()
        && !object.contains_key("clis")
        && let Some(agents) = object.remove("agents")
    {
        object.insert("clis".into(), agents);
    }
    serde_json::from_value(value).map_err(failure)
}
