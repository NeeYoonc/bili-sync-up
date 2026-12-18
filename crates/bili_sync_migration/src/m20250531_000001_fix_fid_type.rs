use sea_orm::Statement;
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 重建 favorite 修正 f_id 类型时，保留上游 v2.x/旧版本已经存在的列：
        // 原实现只复制 id/f_id/name/path/created_at/latest_row_at，上游库里已有的
        // enabled（启用状态）与 filter_option（画质/编码筛选）会被静默丢掉，
        // 后续迁移只会补回默认值/空列，用户源配置就丢了。
        rebuild_favorite(manager, "BIGINT").await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 回滚：将 BIGINT 改回 INTEGER，同时保留已存在的 enabled / filter_option。
        rebuild_favorite(manager, "INTEGER").await
    }
}

async fn rebuild_favorite(manager: &SchemaManager<'_>, f_id_type: &str) -> Result<(), DbErr> {
    let db = manager.get_connection();

    let has_latest_row_at = table_has_column(manager, "favorite", "latest_row_at").await?;
    let has_enabled = table_has_column(manager, "favorite", "enabled").await?;
    let has_filter_option = table_has_column(manager, "favorite", "filter_option").await?;

    // SQLite 不支持直接修改列类型，需要重建表。
    let create_sql = format!(
        "CREATE TABLE favorite_temp (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            f_id {f_id_type} UNIQUE NOT NULL,
            name TEXT NOT NULL,
            path TEXT NOT NULL,
            created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL,
            latest_row_at TIMESTAMP DEFAULT '1970-01-01 00:00:00' NOT NULL,
            enabled BOOLEAN NOT NULL DEFAULT 1,
            filter_option JSON NULL
        )"
    );
    db.execute_unprepared(&create_sql).await?;

    let mut insert_columns = vec!["id", "f_id", "name", "path", "created_at"];
    let mut select_columns = vec!["id", "f_id", "name", "path", "created_at"];
    if has_latest_row_at {
        insert_columns.push("latest_row_at");
        select_columns.push("latest_row_at");
    }
    if has_enabled {
        insert_columns.push("enabled");
        select_columns.push("enabled");
    }
    if has_filter_option {
        insert_columns.push("filter_option");
        select_columns.push("filter_option");
    }
    let copy_sql = format!(
        "INSERT INTO favorite_temp ({}) SELECT {} FROM favorite",
        insert_columns.join(", "),
        select_columns.join(", ")
    );
    db.execute_unprepared(&copy_sql).await?;

    db.execute_unprepared("DROP TABLE favorite").await?;
    db.execute_unprepared("ALTER TABLE favorite_temp RENAME TO favorite")
        .await?;

    Ok(())
}

async fn table_has_column(manager: &SchemaManager<'_>, table_name: &str, column_name: &str) -> Result<bool, DbErr> {
    let backend = manager.get_connection().get_database_backend();
    let sql = format!(
        "SELECT COUNT(*) FROM pragma_table_info('{}') WHERE name = '{}'",
        table_name.replace('\'', "''"),
        column_name.replace('\'', "''")
    );
    let result = manager
        .get_connection()
        .query_one(Statement::from_string(backend, sql))
        .await?;
    Ok(result.and_then(|row| row.try_get_by_index(0).ok()).unwrap_or(0) >= 1)
}
