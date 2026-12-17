use sea_orm_migration::prelude::*;

/// 兼容上游 v2.12 的 `m20260821_025000_mark_empty_tags_for_refetch`：
/// 把历史遗留的空标签数组（`tags = '[]'`）置空，让扫描时重新从接口取真实标签。
///
/// 纯 UPDATE，重复执行安全；全新库无数据时不受影响。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("UPDATE video SET tags = NULL WHERE tags = '[]'")
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
