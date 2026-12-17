use sea_orm_migration::prelude::*;

/// 兼容上游 v2.12 的 `m20260324_055217_add_staff`（给 `video` 加联合投稿 `staff` 列）。
///
/// 本项目的实体和查询都不使用 `video.staff`（联合投稿信息在 `staff_info`，由
/// `m20250717_000001_add_staff_info` 负责），因此这里保持空操作：
/// 原先生库的迁移记录与上游对齐，同时不会给已有原生库制造额外列。
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
