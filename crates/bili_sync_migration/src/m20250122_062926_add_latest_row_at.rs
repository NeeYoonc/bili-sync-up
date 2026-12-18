use sea_orm::Statement;
use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 为四张 video source 表添加 latest_row_at 字段，表示该列表处理到的最新时间。
        // 上游 bili-sync 的老库可能已经自带 latest_row_at（但没有这条迁移记录），
        // 所以逐表检查列是否存在，避免 duplicate column name。
        add_column_if_missing(
            manager,
            "favorite",
            Favorite::Table,
            "latest_row_at",
            timestamp(Favorite::LatestRowAt).default("1970-01-01 00:00:00"),
        )
        .await?;
        add_column_if_missing(
            manager,
            "collection",
            Collection::Table,
            "latest_row_at",
            timestamp(Collection::LatestRowAt).default("1970-01-01 00:00:00"),
        )
        .await?;
        add_column_if_missing(
            manager,
            "watch_later",
            WatchLater::Table,
            "latest_row_at",
            timestamp(WatchLater::LatestRowAt).default("1970-01-01 00:00:00"),
        )
        .await?;
        add_column_if_missing(
            manager,
            "submission",
            Submission::Table,
            "latest_row_at",
            timestamp(Submission::LatestRowAt).default("1970-01-01 00:00:00"),
        )
        .await?;
        // 手动写 SQL 更新这四张表的 latest 字段到当前取值
        let db = manager.get_connection();
        db.execute_unprepared(
            "UPDATE favorite SET latest_row_at = (SELECT IFNULL(MAX(favtime), '1970-01-01 00:00:00') FROM video WHERE favorite_id = favorite.id)",
        )
        .await?;
        db.execute_unprepared(
            "UPDATE collection SET latest_row_at = (SELECT IFNULL(MAX(pubtime), '1970-01-01 00:00:00') FROM video WHERE collection_id = collection.id)",
        )
        .await?;
        db.execute_unprepared(
            "UPDATE watch_later SET latest_row_at = (SELECT IFNULL(MAX(favtime), '1970-01-01 00:00:00') FROM video WHERE watch_later_id = watch_later.id)",
        )
        .await?;
        db.execute_unprepared(
            "UPDATE submission SET latest_row_at = (SELECT IFNULL(MAX(ctime), '1970-01-01 00:00:00') FROM video WHERE submission_id = submission.id)",
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        drop_column_if_exists(manager, "favorite", "latest_row_at").await?;
        drop_column_if_exists(manager, "collection", "latest_row_at").await?;
        drop_column_if_exists(manager, "watch_later", "latest_row_at").await?;
        drop_column_if_exists(manager, "submission", "latest_row_at").await
    }
}

async fn add_column_if_missing<T>(
    manager: &SchemaManager<'_>,
    table_name: &str,
    table: T,
    column_name: &str,
    column_def: &mut ColumnDef,
) -> Result<(), DbErr>
where
    T: IntoIden + Clone + 'static,
{
    if !table_has_column(manager, table_name, column_name).await? {
        manager
            .alter_table(Table::alter().table(table).add_column(column_def.to_owned()).to_owned())
            .await?;
    }
    Ok(())
}

async fn drop_column_if_exists(manager: &SchemaManager<'_>, table_name: &str, column_name: &str) -> Result<(), DbErr> {
    if table_has_column(manager, table_name, column_name).await? {
        manager
            .get_connection()
            .execute_unprepared(&format!(
                "ALTER TABLE {} DROP COLUMN {}",
                table_name.replace('\'', "''"),
                column_name.replace('\'', "''")
            ))
            .await?;
    }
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

#[derive(DeriveIden, Clone)]
enum Favorite {
    Table,
    LatestRowAt,
}

#[derive(DeriveIden, Clone)]
enum Collection {
    Table,
    LatestRowAt,
}

#[derive(DeriveIden, Clone)]
enum WatchLater {
    Table,
    LatestRowAt,
}

#[derive(DeriveIden, Clone)]
enum Submission {
    Table,
    LatestRowAt,
}
