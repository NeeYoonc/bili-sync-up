use sea_orm::Statement;
use sea_orm_migration::prelude::*;

/// 兼容上游 v2.12 的 `m20260712_123205_add_filter_option`：上游已给 collection /
/// favorite / submission / watch_later 加过 `filter_option`。
///
/// 本项目的 `m20260718` 会给包含 video_source 在内的 5 张表统一补该列，这里按
/// 「缺列才加」兜底，对上游库、原生库和全新库重复执行都安全。
#[derive(DeriveMigrationName)]
pub struct Migration;

const TABLES: [&str; 4] = ["collection", "favorite", "submission", "watch_later"];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in TABLES {
            if !table_has_column(manager, table, "filter_option").await? {
                manager
                    .alter_table(
                        Table::alter()
                            .table(Alias::new(table))
                            .add_column(ColumnDef::new(Alias::new("filter_option")).json().null())
                            .to_owned(),
                    )
                    .await?;
            }
        }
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
