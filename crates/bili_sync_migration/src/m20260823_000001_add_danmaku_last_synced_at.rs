use sea_orm::Statement;
use sea_orm_migration::prelude::*;

/// 兼容上游 v2.12 的 `m20260823_000001_add_danmaku_last_synced_at`：
/// 给 `page` 补 `danmaku_last_synced_at` 列，并给「弹幕子任务已完成」的历史分页回填
/// 同步时间，避免升级后对所有旧分页重跑一次弹幕同步。
///
/// 本项目的 `m20260414` 已可能建过该列，这里按「缺列才加」兜底；回填
/// 用 `IS NULL` 限定，重复执行安全，也不会覆盖已有的同步时间。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        if !table_has_column(manager, "page", "danmaku_last_synced_at").await? {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new("page"))
                        .add_column(ColumnDef::new(Alias::new("danmaku_last_synced_at")).string().null())
                        .to_owned(),
                )
                .await?;
        }
        // download_status 里从低位起第 3 组（位 9..11）是弹幕子任务状态，7 表示已完成。
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE page SET danmaku_last_synced_at = CURRENT_TIMESTAMP \
                 WHERE danmaku_last_synced_at IS NULL \
                   AND ((download_status >> 9) & 7) = 7",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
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
