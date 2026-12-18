use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use anyhow::Result;
use chrono::{Duration, Local, NaiveDate, NaiveDateTime, NaiveTime};
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter, Set};
use tracing::{debug, error, info, warn};

use crate::adapter::Args;
use crate::bilibili::{self, BiliClient, CollectionItem, CollectionType, Submission};
use crate::config::Config;
use crate::initialization;
use crate::task::TASK_CONTROLLER;
use crate::unified_downloader::UnifiedDownloader;
use crate::utils::file_logger;
use crate::utils::live_updates::notify_video_sources_changed;
use crate::utils::notification::SourceScanResult;
use crate::utils::scan_collector::ScanCollector;
use crate::utils::scan_id_tracker::{
    get_last_scanned_ids, group_sources_by_new_old, update_last_scanned_ids, LastScannedIds, MaxIdRecorder,
    SourceScanState, SourceType, VideoSourceWithId,
};
use crate::utils::time_format::{now_naive, now_standard_string, parse_time_string, STANDARD_TIME_FORMAT};
use crate::workflow::process_video_source;
use bili_sync_entity::entities;

const VIDEO_DOWNLOADER_LOG_TARGET: &str = "bili_sync::task::video_downloader";
const DAILY_CREDENTIAL_REFRESH_HOUR: u32 = 1;
const LOGIN_EXPIRED_NOTIFICATION_TITLE: &str = "B站登录状态异常";
const LOGIN_EXPIRED_NOTIFICATION_MESSAGE: &str =
    "检测到B站登录状态过期或未登录，自动刷新 Cookie 失败；请重新扫码登录或更新整套认证信息（SESSDATA、bili_jct、DedeUserID、ac_time_value）";
const CREDENTIAL_REFRESH_NETWORK_NOTIFICATION_TITLE: &str = "B站凭据自动刷新暂时失败";
const CREDENTIAL_REFRESH_NETWORK_NOTIFICATION_MESSAGE: &str =
    "每日B站凭据刷新时网络请求失败，暂时无法确认登录状态；本次不要求重新扫码，下一次会继续自动刷新";

fn is_submission_lookup_retryable_error(err: &anyhow::Error) -> bool {
    matches!(
        crate::error::ErrorClassifier::classify_error(err).error_type,
        crate::error::ErrorType::Timeout | crate::error::ErrorType::Network
    )
}

fn scan_strategy_enabled(config: &Config) -> bool {
    config.submission_scan_strategy.batch_size > 0 || config.submission_scan_strategy.adaptive_enabled
}

fn scan_strategy_applies_to(source_type: SourceType) -> bool {
    matches!(
        source_type,
        SourceType::Collection | SourceType::Favorite | SourceType::Submission
    )
}

fn source_type_label(source_type: SourceType) -> &'static str {
    match source_type {
        SourceType::Collection => "合集",
        SourceType::Favorite => "收藏夹",
        SourceType::Submission => "UP主投稿",
        SourceType::WatchLater => "稍后再看",
        SourceType::Bangumi => "番剧",
        SourceType::Pugv => "课程",
        SourceType::Manga => "漫画",
    }
}

/// 扫描源类型对应的数据库 source_type 字符串（与删除接口、`delete_video_source_record_exists` 一致）。
fn source_type_storage_key(source_type: SourceType) -> &'static str {
    match source_type {
        SourceType::Collection => "collection",
        SourceType::Favorite => "favorite",
        SourceType::Submission => "submission",
        SourceType::WatchLater => "watch_later",
        SourceType::Bangumi => "bangumi",
        SourceType::Pugv => "pugv",
        SourceType::Manga => "manga",
    }
}

fn parse_time_or_min(time_str: Option<&str>) -> NaiveDateTime {
    time_str.and_then(parse_time_string).unwrap_or_else(|| {
        NaiveDateTime::new(
            NaiveDate::from_ymd_opt(1970, 1, 1).unwrap(),
            NaiveTime::from_hms_opt(0, 0, 0).unwrap(),
        )
    })
}

fn format_wbi_fetch_failure_message(err: &anyhow::Error) -> String {
    let error_text = format!("{:#}", err);
    let lower = error_text.to_lowercase();

    if lower.contains("operation timed out") || lower.contains("timed out") || lower.contains("deadline has elapsed") {
        "获取B站签名信息失败：请求超时，可能与当前登录状态或网络环境有关，可尝试重新登录B站账号".to_string()
    } else {
        format!("获取B站签名信息失败: {}", error_text)
    }
}

fn is_wbi_login_expired_error(err: &anyhow::Error) -> bool {
    let error_msg = format!("{:#}", err);
    error_msg.contains("status code: -101")
        || error_msg.contains("账号未登录")
        || error_msg.contains("no credential found")
}

fn is_wbi_fetch_retryable_error(err: &anyhow::Error) -> bool {
    if is_wbi_login_expired_error(err) {
        return false;
    }

    matches!(
        crate::error::ErrorClassifier::classify_error(err).error_type,
        crate::error::ErrorType::Network | crate::error::ErrorType::Timeout | crate::error::ErrorType::ServerError
    )
}

fn is_credential_refresh_transient_error(err: &anyhow::Error) -> bool {
    if is_wbi_login_expired_error(err) {
        return false;
    }

    if matches!(
        crate::error::ErrorClassifier::classify_error(err).error_type,
        crate::error::ErrorType::Network
            | crate::error::ErrorType::Timeout
            | crate::error::ErrorType::RateLimit
            | crate::error::ErrorType::ServerError
    ) {
        return true;
    }

    let error_text = format!("{:#}", err).to_lowercase();
    error_text.contains("error sending request")
        || error_text.contains("tcp connect error")
        || error_text.contains("address not available")
        || error_text.contains("connection refused")
        || error_text.contains("network")
        || error_text.contains("timed out")
        || error_text.contains("timeout")
}

async fn fetch_wbi_mixin_key_with_retry(bili_client: &BiliClient) -> Result<Option<String>> {
    const MAX_ATTEMPTS: usize = 3;
    const RETRY_DELAYS_SECONDS: [u64; MAX_ATTEMPTS - 1] = [2, 5];

    for attempt in 1..=MAX_ATTEMPTS {
        match bili_client.wbi_img().await.map(|wbi_img| wbi_img.into()) {
            Ok(mixin_key) => return Ok(mixin_key),
            Err(err) if attempt < MAX_ATTEMPTS && is_wbi_fetch_retryable_error(&err) => {
                let delay_secs = RETRY_DELAYS_SECONDS[attempt - 1];
                warn!(
                    "获取B站签名信息失败，{} 秒后进行第 {}/{} 次重试: {:#}",
                    delay_secs,
                    attempt + 1,
                    MAX_ATTEMPTS,
                    err
                );
                tokio::time::sleep(tokio::time::Duration::from_secs(delay_secs)).await;
            }
            Err(err) => return Err(err),
        }
    }

    unreachable!("WBI retry loop should return from success or final error")
}

fn calc_submission_next_delay_secs(base_interval_secs: u64, streak: i32, max_hours: u64) -> u64 {
    let multipliers: [u64; 5] = [1, 3, 9, 36, 72];
    let idx = (streak.max(0) as usize).min(multipliers.len() - 1);
    let delay = base_interval_secs.saturating_mul(multipliers[idx]);
    let cap = max_hours.clamp(1, 168).saturating_mul(3600);
    delay.min(cap).max(base_interval_secs)
}

fn calc_scan_state(
    current_streak: i32,
    new_video_count: Option<usize>,
    is_risk_control: bool,
    config: &Config,
) -> (String, i32) {
    let now = now_naive();
    let base_interval_secs = config.interval;
    let max_hours = config.submission_scan_strategy.adaptive_max_hours;

    let (next_dt, new_streak) = if is_risk_control {
        let delay = calc_submission_next_delay_secs(base_interval_secs, 1, max_hours);
        (now + Duration::seconds(delay as i64), current_streak)
    } else if let Some(new_video_count) = new_video_count {
        if new_video_count > 0 {
            (now + Duration::seconds(base_interval_secs as i64), 0)
        } else {
            let streak = current_streak.saturating_add(1);
            let delay = calc_submission_next_delay_secs(base_interval_secs, streak, max_hours);
            (now + Duration::seconds(delay as i64), streak)
        }
    } else {
        (now + Duration::seconds(base_interval_secs as i64), current_streak)
    };

    (next_dt.format(STANDARD_TIME_FORMAT).to_string(), new_streak)
}

fn update_collection_or_favorite_scan_state(
    last_scanned_ids: &mut LastScannedIds,
    source: &VideoSourceWithId,
    new_video_count: Option<usize>,
    is_risk_control: bool,
    config: &Config,
) {
    if !scan_strategy_enabled(config) || !matches!(source.source_type, SourceType::Collection | SourceType::Favorite) {
        return;
    }

    let current = last_scanned_ids
        .source_scan_state(source.source_type, source.id)
        .cloned()
        .unwrap_or_default();
    let (next_scan_at, no_update_streak) =
        calc_scan_state(current.no_update_streak, new_video_count, is_risk_control, config);

    last_scanned_ids.set_source_scan_state(
        source.source_type,
        source.id,
        SourceScanState {
            last_scan_at: Some(now_standard_string()),
            next_scan_at: Some(next_scan_at),
            no_update_streak,
        },
    );
}

struct RoundSourceSelection {
    sources: Vec<VideoSourceWithId>,
    eligible_total: usize,
    eligible_selected: usize,
}

fn select_sources_for_round(
    new_sources: Vec<VideoSourceWithId>,
    old_sources: Vec<VideoSourceWithId>,
    batch_size: usize,
) -> RoundSourceSelection {
    let mut new_eligible = Vec::new();
    let mut new_regular = Vec::new();
    let mut old_eligible = Vec::new();
    let mut old_regular = Vec::new();

    for source in new_sources {
        if scan_strategy_applies_to(source.source_type) {
            new_eligible.push(source);
        } else {
            new_regular.push(source);
        }
    }
    for source in old_sources {
        if scan_strategy_applies_to(source.source_type) {
            old_eligible.push(source);
        } else {
            old_regular.push(source);
        }
    }

    new_eligible.sort_by_key(|source| source.id);
    // 最久未扫描的源优先。新源没有 last_scan_at，已在上面单独优先。
    old_eligible.sort_by_key(|source| (parse_time_or_min(source.last_scan_at.as_deref()), source.id));

    let eligible_total = new_eligible.len() + old_eligible.len();
    let mut selected = new_eligible;
    selected.extend(old_eligible);
    if batch_size > 0 {
        selected.truncate(batch_size);
    }
    let eligible_selected = selected.len();

    selected.extend(new_regular);
    selected.extend(old_regular);

    RoundSourceSelection {
        sources: selected,
        eligible_total,
        eligible_selected,
    }
}

async fn update_submission_scan_state_success(
    connection: &DatabaseConnection,
    submission_id: i32,
    new_video_count: usize,
    config: &Config,
) -> Result<()> {
    let Some(model) = entities::submission::Entity::find_by_id(submission_id)
        .one(connection)
        .await?
    else {
        return Ok(());
    };

    let now = now_naive();
    let now_str = now_standard_string();

    let base_interval_secs = config.interval;
    let max_hours = config.submission_scan_strategy.adaptive_max_hours;

    let (next_dt, new_streak) = if new_video_count > 0 {
        (now + Duration::seconds(base_interval_secs as i64), 0)
    } else {
        let streak = model.no_update_streak.saturating_add(1);
        let delay = calc_submission_next_delay_secs(base_interval_secs, streak, max_hours);
        (now + Duration::seconds(delay as i64), streak)
    };

    let mut active: entities::submission::ActiveModel = model.into();
    active.last_scan_at = Set(Some(now_str));
    active.next_scan_at = Set(Some(next_dt.format(STANDARD_TIME_FORMAT).to_string()));
    active.no_update_streak = Set(new_streak);
    active.update(connection).await?;

    Ok(())
}

async fn update_submission_scan_state_error(
    connection: &DatabaseConnection,
    submission_id: i32,
    is_risk_control: bool,
    config: &Config,
) -> Result<()> {
    let Some(model) = entities::submission::Entity::find_by_id(submission_id)
        .one(connection)
        .await?
    else {
        return Ok(());
    };

    let now = now_naive();
    let now_str = now_standard_string();

    let base_interval_secs = config.interval;
    let max_hours = config.submission_scan_strategy.adaptive_max_hours;

    let delay = if is_risk_control {
        calc_submission_next_delay_secs(base_interval_secs, 1, max_hours)
    } else {
        base_interval_secs
    };
    let next_dt = now + Duration::seconds(delay as i64);

    let mut active: entities::submission::ActiveModel = model.into();
    active.last_scan_at = Set(Some(now_str));
    active.next_scan_at = Set(Some(next_dt.format(STANDARD_TIME_FORMAT).to_string()));
    active.update(connection).await?;

    Ok(())
}

fn is_submission_first_page_empty_error(err: &anyhow::Error) -> bool {
    let error_text = format!("{:#}", err);
    error_text.contains("no medias found in upper") && error_text.contains("page 1")
}

fn is_collection_not_found_error(err: &anyhow::Error) -> bool {
    let error_text = format!("{:#}", err).to_lowercase();
    (error_text.contains("status code: -404") || error_text.contains("not found"))
        && (error_text.contains("啥都木有") || error_text.contains("not found"))
}

fn is_watch_later_empty_error(err: &anyhow::Error) -> bool {
    let error_text = format!("{:#}", err);
    error_text.contains("No videos found in watch later list")
}

async fn send_source_status_notification(title: &str, message: &str, context: Option<&str>) {
    if let Err(notify_err) = crate::utils::notification::send_error_notification(title, message, context).await {
        warn!("发送通知失败: {}", notify_err);
    }
}

fn add_video_downloader_log_entry(level: crate::api::handler::LogLevel, message: &str) {
    crate::api::handler::add_log_entry(
        level,
        message.to_string(),
        Some(VIDEO_DOWNLOADER_LOG_TARGET.to_string()),
    );
}

async fn record_login_expired_warning(message: &str, context: Option<&str>) {
    add_video_downloader_log_entry(crate::api::handler::LogLevel::Warn, message);
    send_source_status_notification(LOGIN_EXPIRED_NOTIFICATION_TITLE, message, context).await;
}

async fn record_credential_refresh_network_warning(context: Option<&str>) {
    add_video_downloader_log_entry(
        crate::api::handler::LogLevel::Warn,
        CREDENTIAL_REFRESH_NETWORK_NOTIFICATION_MESSAGE,
    );
    send_source_status_notification(
        CREDENTIAL_REFRESH_NETWORK_NOTIFICATION_TITLE,
        CREDENTIAL_REFRESH_NETWORK_NOTIFICATION_MESSAGE,
        context,
    )
    .await;
}

fn next_daily_credential_refresh_after(now: NaiveDateTime) -> NaiveDateTime {
    let refresh_time = NaiveTime::from_hms_opt(DAILY_CREDENTIAL_REFRESH_HOUR, 0, 0).unwrap();
    let today_refresh = NaiveDateTime::new(now.date(), refresh_time);
    if now < today_refresh {
        today_refresh
    } else {
        today_refresh + Duration::days(1)
    }
}

fn next_daily_credential_refresh_wait() -> (NaiveDateTime, StdDuration) {
    let now = Local::now().naive_local();
    let next_run = next_daily_credential_refresh_after(now);
    let wait = (next_run - now).to_std().unwrap_or_else(|_| StdDuration::from_secs(0));
    (next_run, wait)
}

pub async fn credential_refresh_scheduler() {
    let bili_client = BiliClient::new(String::new());

    loop {
        let (next_run, wait) = next_daily_credential_refresh_wait();
        info!(
            "B站凭据自动刷新任务已启动，下次强制刷新时间: {}",
            next_run.format(STANDARD_TIME_FORMAT)
        );
        tokio::time::sleep(wait).await;

        info!("开始执行每日B站凭据强制刷新任务");
        match bili_client.refresh_credential(true).await {
            Ok(_) => info!("每日B站凭据强制刷新任务执行完毕"),
            Err(err) => {
                let context = format!("每日自动刷新失败: {:#}", err);
                if is_credential_refresh_transient_error(&err) {
                    warn!("每日B站凭据强制刷新任务暂时失败: {:#}", err);
                    record_credential_refresh_network_warning(Some(context.as_str())).await;
                } else {
                    warn!("每日B站凭据强制刷新任务失败: {:#}", err);
                    record_login_expired_warning(LOGIN_EXPIRED_NOTIFICATION_MESSAGE, Some(context.as_str())).await;
                }
            }
        }
    }
}

async fn try_disable_cancelled_submission_source(
    connection: &DatabaseConnection,
    bili_client: &BiliClient,
    source: &VideoSourceWithId,
    err: &anyhow::Error,
) -> Result<Option<(String, String)>> {
    if source.source_type != SourceType::Submission || !is_submission_first_page_empty_error(err) {
        return Ok(None);
    }

    let Args::Submission { upper_id } = &source.args else {
        return Ok(None);
    };

    let Some(model) = entities::submission::Entity::find_by_id(source.id)
        .one(connection)
        .await?
    else {
        return Ok(None);
    };

    let mut resolved_name = model.upper_name.clone();
    let mut disable_reason = if resolved_name == "账号已注销" {
        Some("已注销")
    } else {
        None
    };

    if disable_reason.is_none() {
        match Submission::new(bili_client, upper_id.clone())
            .get_account_status()
            .await
        {
            Ok(status) => {
                resolved_name = status.name;
                if resolved_name == "账号已注销" {
                    disable_reason = Some("已注销");
                } else if status.control == 1 || status.silence == 1 {
                    disable_reason = Some("已封禁");
                }
            }
            Err(fetch_err) => {
                if is_submission_lookup_retryable_error(&fetch_err) {
                    warn!(
                        "回查UP主投稿源账号状态超时/网络失败，跳过自动停用判定 (submission_id: {}, upper_id: {}): {}",
                        source.id, upper_id, fetch_err
                    );
                    return Ok(None);
                }

                debug!(
                    "回查UP主投稿源账号状态失败，回退到基础信息判断 (submission_id: {}, upper_id: {}): {}",
                    source.id, upper_id, fetch_err
                );
                match Submission::new(bili_client, upper_id.clone()).get_info().await {
                    Ok(upper) => {
                        resolved_name = upper.name;
                        if resolved_name == "账号已注销" {
                            disable_reason = Some("已注销");
                        }
                    }
                    Err(fallback_err) => {
                        if is_submission_lookup_retryable_error(&fallback_err) {
                            warn!(
                                "回退获取UP主投稿源基础信息超时/网络失败，暂不自动停用该源 (submission_id: {}, upper_id: {}): {}",
                                source.id, upper_id, fallback_err
                            );
                        } else {
                            debug!(
                                "回退获取UP主投稿源基础信息失败，暂不自动停用该源 (submission_id: {}, upper_id: {}): {}",
                                source.id, upper_id, fallback_err
                            );
                        }
                    }
                }
            }
        }
    }

    let disable_reason = disable_reason.unwrap_or("无视频投稿");

    let now_str = now_standard_string();
    let mut active: entities::submission::ActiveModel = model.into();
    active.upper_name = Set(resolved_name.clone());
    active.enabled = Set(false);
    active.last_scan_at = Set(Some(now_str));
    active.next_scan_at = Set(None);
    active.update(connection).await?;

    Ok(Some((resolved_name, disable_reason.to_string())))
}

async fn try_disable_invalid_collection_source(
    connection: &DatabaseConnection,
    source: &VideoSourceWithId,
    err: &anyhow::Error,
) -> Result<Option<(String, String)>> {
    if source.source_type != SourceType::Collection || !is_collection_not_found_error(err) {
        return Ok(None);
    }

    let Some(model) = entities::collection::Entity::find_by_id(source.id)
        .one(connection)
        .await?
    else {
        return Ok(None);
    };

    let source_name = model.name.clone();
    let mut active: entities::collection::ActiveModel = model.into();
    active.enabled = Set(false);
    active.update(connection).await?;

    Ok(Some((source_name, "合集已失效".to_string())))
}

async fn try_disable_empty_watch_later_source(
    connection: &DatabaseConnection,
    source: &VideoSourceWithId,
    err: &anyhow::Error,
) -> Result<Option<String>> {
    if source.source_type != SourceType::WatchLater || !is_watch_later_empty_error(err) {
        return Ok(None);
    }

    let Some(model) = entities::watch_later::Entity::find_by_id(source.id)
        .one(connection)
        .await?
    else {
        return Ok(None);
    };

    let mut active: entities::watch_later::ActiveModel = model.into();
    active.enabled = Set(false);
    active.update(connection).await?;

    Ok(Some("稍后再看".to_string()))
}

/// 从数据库加载所有视频源的函数
async fn load_video_sources_from_db(
    config: &Config,
    connection: &Arc<DatabaseConnection>,
    last_scanned_ids: &LastScannedIds,
) -> Result<Vec<VideoSourceWithId>, Box<dyn std::error::Error + Send + Sync>> {
    let mut video_sources = Vec::new();
    let strategy_enabled = scan_strategy_enabled(config);

    // 加载合集源（只加载启用的）
    let mut collections = entities::collection::Entity::find()
        .filter(entities::collection::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    if strategy_enabled {
        let now = now_naive();
        if config.submission_scan_strategy.adaptive_enabled {
            collections.retain(|collection| {
                last_scanned_ids
                    .source_scan_state(SourceType::Collection, collection.id)
                    .and_then(|state| state.next_scan_at.as_deref())
                    .and_then(parse_time_string)
                    .map(|next_scan_at| next_scan_at <= now)
                    .unwrap_or(true)
            });
        }
        collections.sort_by_key(|collection| {
            let state = last_scanned_ids.source_scan_state(SourceType::Collection, collection.id);
            let scan_time = if config.submission_scan_strategy.adaptive_enabled {
                state.and_then(|state| state.next_scan_at.as_deref())
            } else {
                state.and_then(|state| state.last_scan_at.as_deref())
            };
            (parse_time_or_min(scan_time), collection.id)
        });
    }

    for collection in collections {
        // 创建拥有的CollectionItem来匹配现有的Args结构
        let collection_type = if collection.r#type == 1 {
            CollectionType::Series
        } else {
            CollectionType::Season
        };

        let collection_item = CollectionItem {
            mid: collection.m_id.to_string(),
            sid: collection.s_id.to_string(),
            collection_type,
        };

        video_sources.push(VideoSourceWithId {
            id: collection.id,
            args: Args::Collection { collection_item },
            path: PathBuf::from(collection.path),
            source_type: SourceType::Collection,
            last_scan_at: last_scanned_ids
                .source_scan_state(SourceType::Collection, collection.id)
                .and_then(|state| state.last_scan_at.clone()),
        });
    }

    // 加载收藏夹源（只加载启用的）
    let mut favorites = entities::favorite::Entity::find()
        .filter(entities::favorite::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    if strategy_enabled {
        let now = now_naive();
        if config.submission_scan_strategy.adaptive_enabled {
            favorites.retain(|favorite| {
                last_scanned_ids
                    .source_scan_state(SourceType::Favorite, favorite.id)
                    .and_then(|state| state.next_scan_at.as_deref())
                    .and_then(parse_time_string)
                    .map(|next_scan_at| next_scan_at <= now)
                    .unwrap_or(true)
            });
        }
        favorites.sort_by_key(|favorite| {
            let state = last_scanned_ids.source_scan_state(SourceType::Favorite, favorite.id);
            let scan_time = if config.submission_scan_strategy.adaptive_enabled {
                state.and_then(|state| state.next_scan_at.as_deref())
            } else {
                state.and_then(|state| state.last_scan_at.as_deref())
            };
            (parse_time_or_min(scan_time), favorite.id)
        });
    }

    for favorite in favorites {
        let fid = favorite.f_id.to_string();
        video_sources.push(VideoSourceWithId {
            id: favorite.id,
            args: Args::Favorite { fid },
            path: PathBuf::from(favorite.path),
            source_type: SourceType::Favorite,
            last_scan_at: last_scanned_ids
                .source_scan_state(SourceType::Favorite, favorite.id)
                .and_then(|state| state.last_scan_at.clone()),
        });
    }

    // 加载UP主投稿源（只加载启用的）
    let mut submissions = entities::submission::Entity::find()
        .filter(entities::submission::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    if strategy_enabled && !submissions.is_empty() {
        let now = now_naive();
        let tracker = crate::bilibili::submission::SUBMISSION_PAGE_TRACKER.read().unwrap();

        let mut checkpoint = Vec::new();
        let mut due = Vec::new();

        for submission in submissions.into_iter() {
            let upper_id_str = submission.upper_id.to_string();

            if tracker.contains_key(&upper_id_str) {
                checkpoint.push(submission);
                continue;
            }

            if config.submission_scan_strategy.adaptive_enabled {
                let next_scan_at = last_scanned_ids
                    .source_scan_state(SourceType::Submission, submission.id)
                    .and_then(|state| state.next_scan_at.as_deref())
                    .or(submission.next_scan_at.as_deref());
                if let Some(next_scan_at) = next_scan_at {
                    if let Some(next_dt) = parse_time_string(next_scan_at) {
                        if next_dt > now {
                            continue;
                        }
                    }
                }
            }

            due.push(submission);
        }

        if config.submission_scan_strategy.adaptive_enabled {
            due.sort_by_key(|submission| {
                let next_scan_at = last_scanned_ids
                    .source_scan_state(SourceType::Submission, submission.id)
                    .and_then(|state| state.next_scan_at.as_deref())
                    .or(submission.next_scan_at.as_deref());
                (parse_time_or_min(next_scan_at), submission.id)
            });
        } else {
            due.sort_by_key(|submission| {
                let last_scan_at = last_scanned_ids
                    .source_scan_state(SourceType::Submission, submission.id)
                    .and_then(|state| state.last_scan_at.as_deref())
                    .or(submission.last_scan_at.as_deref());
                (parse_time_or_min(last_scan_at), submission.id)
            });
        }
        checkpoint.sort_by_key(|s| s.id);

        checkpoint.extend(due);
        submissions = checkpoint;
    }

    for submission in submissions {
        let upper_id = submission.upper_id.to_string();
        let last_scan_at = last_scanned_ids
            .source_scan_state(SourceType::Submission, submission.id)
            .and_then(|state| state.last_scan_at.clone())
            .or(submission.last_scan_at);
        video_sources.push(VideoSourceWithId {
            id: submission.id,
            args: Args::Submission { upper_id },
            path: PathBuf::from(submission.path),
            source_type: SourceType::Submission,
            last_scan_at,
        });
    }

    // 加载稍后观看源（只加载启用的）
    let watch_later_sources = entities::watch_later::Entity::find()
        .filter(entities::watch_later::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    for watch_later in watch_later_sources {
        video_sources.push(VideoSourceWithId {
            id: watch_later.id,
            args: Args::WatchLater,
            path: PathBuf::from(watch_later.path),
            source_type: SourceType::WatchLater,
            last_scan_at: None,
        });
    }

    // 加载番剧源（只加载启用的）
    let bangumi_sources = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(1))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    for bangumi in bangumi_sources {
        video_sources.push(VideoSourceWithId {
            id: bangumi.id,
            args: Args::Bangumi {
                season_id: bangumi.season_id,
                media_id: bangumi.media_id,
                ep_id: bangumi.ep_id,
            },
            path: PathBuf::from(bangumi.path),
            source_type: SourceType::Bangumi,
            last_scan_at: None,
        });
    }

    // 加载课程（pugv）源（只加载启用的）
    let pugv_sources = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(2))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    for pugv in pugv_sources {
        video_sources.push(VideoSourceWithId {
            id: pugv.id,
            args: Args::Pugv {
                season_id: pugv.season_id,
                ep_id: pugv.ep_id,
            },
            path: PathBuf::from(pugv.path),
            source_type: SourceType::Pugv,
            last_scan_at: None,
        });
    }

    // 加载漫画源（只加载启用的）
    let manga_sources = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(3))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .all(connection.as_ref())
        .await?;

    for manga in manga_sources {
        let Some(media_id) = manga.media_id.clone() else {
            warn!("漫画源「{}」(ID: {}) 缺少 comic_id，跳过", manga.name, manga.id);
            continue;
        };
        video_sources.push(VideoSourceWithId {
            id: manga.id,
            args: Args::Manga { media_id },
            path: PathBuf::from(manga.path),
            source_type: SourceType::Manga,
            last_scan_at: None,
        });
    }

    Ok(video_sources)
}

/// 统计所有视频源的数量（包括禁用的）
async fn count_all_video_sources(
    connection: &Arc<DatabaseConnection>,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    let mut total_count = 0;

    // 统计合集源
    let collections_count = entities::collection::Entity::find().count(connection.as_ref()).await?;
    total_count += collections_count as usize;

    // 统计收藏夹源
    let favorites_count = entities::favorite::Entity::find().count(connection.as_ref()).await?;
    total_count += favorites_count as usize;

    // 统计UP主投稿源
    let submissions_count = entities::submission::Entity::find().count(connection.as_ref()).await?;
    total_count += submissions_count as usize;

    // 统计稍后观看源
    let watch_later_count = entities::watch_later::Entity::find().count(connection.as_ref()).await?;
    total_count += watch_later_count as usize;

    // 统计番剧源
    let bangumi_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(1))
        .count(connection.as_ref())
        .await?;
    total_count += bangumi_count as usize;

    // 统计课程（pugv）源
    let pugv_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(2))
        .count(connection.as_ref())
        .await?;
    total_count += pugv_count as usize;

    // 统计漫画源
    let manga_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(3))
        .count(connection.as_ref())
        .await?;
    total_count += manga_count as usize;

    Ok(total_count)
}

/// 统计所有“已启用”视频源数量（不区分是否因自适应策略被暂缓）
async fn count_enabled_video_sources(
    connection: &Arc<DatabaseConnection>,
) -> Result<usize, Box<dyn std::error::Error + Send + Sync>> {
    let mut total_count = 0usize;

    let collections_count = entities::collection::Entity::find()
        .filter(entities::collection::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += collections_count as usize;

    let favorites_count = entities::favorite::Entity::find()
        .filter(entities::favorite::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += favorites_count as usize;

    let submissions_count = entities::submission::Entity::find()
        .filter(entities::submission::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += submissions_count as usize;

    let watch_later_count = entities::watch_later::Entity::find()
        .filter(entities::watch_later::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += watch_later_count as usize;

    let bangumi_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(1))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += bangumi_count as usize;

    let pugv_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(2))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += pugv_count as usize;

    let manga_count = entities::video_source::Entity::find()
        .filter(entities::video_source::Column::Type.eq(3))
        .filter(entities::video_source::Column::Enabled.eq(true))
        .count(connection.as_ref())
        .await?;
    total_count += manga_count as usize;

    Ok(total_count)
}

/// 初始化所有视频源的辅助函数
async fn init_all_sources(
    config: &Config,
    connection: &Arc<DatabaseConnection>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // 初始化番剧源
    if let Err(e) = initialization::init_sources(config, connection.as_ref()).await {
        error!("初始化番剧源失败: {}", e);
        return Err(e.into());
    }

    // 注意：其他源的初始化现在依赖数据库，而不是配置文件
    // 这些初始化函数可能需要修改以适应新的架构

    Ok(())
}

/// 单个平台的扫描汇总（日志里要写平台名，不能笼统写成「外源」）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlatformScanTotals {
    /// 平台名，与「扫描完成」推送里的标签一致（抖音 / YouTube / TikTok）。
    label: String,
    /// 该平台本轮扫描成功的源数量。
    sources: usize,
    /// 该平台本轮新增的作品（视频/图文）数量。
    new_videos: usize,
}

/// YouTube/抖音/TikTok 本轮扫描结果的汇总，按平台分开记账。
///
/// 每轮的扫描日志与「扫描完成」推送共用这份口径：只统计扫描成功的源，
/// 扫描失败的源另有单独告警，不混进这里的数字。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct ExternalScanTotals {
    /// 本轮扫描成功的外源数量。
    sources: usize,
    /// 本轮外源新增的作品（视频/图文）数量。
    new_videos: usize,
    /// 本轮扫到新作品的外源数量。
    sources_with_new_content: usize,
    /// 按平台拆分的结果，顺序与扫描顺序一致。
    platforms: Vec<PlatformScanTotals>,
}

impl ExternalScanTotals {
    fn from_results(results: &[SourceScanResult]) -> Self {
        let mut platforms: Vec<PlatformScanTotals> = Vec::new();
        for result in results {
            let new_videos = result.new_videos.len();
            match platforms
                .iter_mut()
                .find(|platform| platform.label == result.source_type)
            {
                Some(platform) => {
                    platform.sources += 1;
                    platform.new_videos += new_videos;
                }
                None => platforms.push(PlatformScanTotals {
                    label: result.source_type.clone(),
                    sources: 1,
                    new_videos,
                }),
            }
        }
        Self {
            sources: results.len(),
            new_videos: results.iter().map(|result| result.new_videos.len()).sum(),
            sources_with_new_content: results.iter().filter(|result| !result.new_videos.is_empty()).count(),
            platforms,
        }
    }

    /// 来源构成文本，例如 `B站 15 + 抖音 7 + YouTube 2`。
    fn source_breakdown(&self, bilibili_sources: usize) -> String {
        let mut parts = vec![format!("B站 {bilibili_sources}")];
        parts.extend(
            self.platforms
                .iter()
                .map(|platform| format!("{} {}", platform.label, platform.sources)),
        );
        parts.join(" + ")
    }

    /// 平台构成文本（不含 B 站），例如 `抖音 7、YouTube 2`。
    fn platform_breakdown(&self) -> String {
        self.platforms
            .iter()
            .map(|platform| format!("{} {}", platform.label, platform.sources))
            .collect::<Vec<_>>()
            .join("、")
    }

    /// 新增作品文本（B 站与各平台分开列），例如 `B站 1 个、抖音 2 个`；
    /// 整轮没有新增时是 `无`。B 站数量直接取本轮推送用的那份统计，保证两边一致。
    fn new_video_breakdown(&self, bilibili_new_videos: usize) -> String {
        let mut parts: Vec<String> = Vec::new();
        if bilibili_new_videos > 0 {
            parts.push(format!("B站 {bilibili_new_videos} 个"));
        }
        parts.extend(
            self.platforms
                .iter()
                .filter(|platform| platform.new_videos > 0)
                .map(|platform| format!("{} {} 个", platform.label, platform.new_videos)),
        );
        if parts.is_empty() {
            "无".to_string()
        } else {
            parts.join("、")
        }
    }
}

/// 启动周期下载视频的任务
pub async fn video_downloader(connection: Arc<DatabaseConnection>) {
    let bili_client = BiliClient::new(String::new());

    // SQLite配置已经在database::setup_database中设置了mmap，不再需要额外的初始化

    // 在启动时初始化所有视频源 - 使用动态配置而非静态CONFIG
    let config = crate::config::reload_config();

    if let Err(e) = init_all_sources(&config, &connection).await {
        error!("启动时初始化视频源失败: {}", e);
    } else {
        debug!("启动时视频源初始化成功");

        // 重新加载配置以获取最新的数据修复设置
        let config = crate::config::reload_config();

        // 检查并填充缺失的视频cid（仅在启用时执行）
        if config.enable_cid_population {
            debug!("检查是否需要填充视频cid...");
            let token = tokio_util::sync::CancellationToken::new();
            if let Err(e) = crate::workflow::populate_missing_video_cids(&bili_client, &connection, token.clone()).await
            {
                error!("填充视频cid失败: {}", e);
            }
        } else {
            debug!("视频CID填充功能已禁用，跳过检查");
        }

        // 修复page表的video_id（仅在启用时执行）
        if config.enable_startup_data_fix {
            debug!("检查是否需要修复page表的video_id...");
            if let Err(e) = crate::workflow::fix_page_video_ids(&connection).await {
                error!("修复page表video_id失败: {}", e);
            }
        } else {
            debug!("启动数据修复功能已禁用，跳过page表video_id修复");
        }
    }

    loop {
        // ========== 扫描任务阶段 ==========
        // 注意：在此阶段不应该中断任务，即使配置更新了也要等待当前扫描完成

        // 队列中的配置操作优先于本轮扫描执行：
        // - 扫描期间用户改配置会先入队，不能等到本轮扫描结束后才生效；
        // - 停止/刷新时也可能留下 pending 配置任务，下一轮开始前必须先清掉。
        match crate::task::process_config_tasks(connection.clone()).await {
            Ok(count) if count > 0 => {
                info!("扫描前优先执行了 {} 个暂存的配置任务", count);
            }
            Ok(_) => {}
            Err(e) => error!("扫描前处理配置任务队列失败: {:#}", e),
        }

        // 检查是否需要暂停扫描任务
        if TASK_CONTROLLER.is_paused() {
            debug!("定时扫描任务已暂停，等待恢复...");
            TASK_CONTROLLER.wait_if_paused().await;
            info!("定时扫描任务已恢复");
        }

        // 整轮扫描活动保护：从本轮开始一直到扫描后处理结束都视为「扫描中」，
        // 覆盖外源扫描与 B 站扫描之间的 set_scanning(false) 空窗，以及扫描结束后的后处理阶段。
        // 释放由 guard 自动完成；后面的 continue 路径同样会触发 Drop，不会遗留状态。
        let round_active_guard = TASK_CONTROLLER.round_active_guard();

        // 每轮开始时轮转日志文件，便于排查问题
        file_logger::rotate_log_files_for_new_round();

        // 重新加载配置
        let config = crate::config::reload_config();

        // 使用直接连接
        let optimized_connection = connection.clone();

        // B 站和 YouTube 共用同一个 UnifiedDownloader 实例。YouTube 仅使用
        // yt-dlp 解析媒体直链，文件下载、分片、aria2 选择和 ffmpeg 合并均走原链路。
        let shared_downloader = if let Some(existing) = TASK_CONTROLLER.get_downloader().await {
            existing
        } else {
            let downloader = UnifiedDownloader::new_smart(bili_client.client.clone()).await;
            let arc = std::sync::Arc::new(downloader);
            TASK_CONTROLLER.set_downloader(Some(arc.clone())).await;
            arc
        };
        TASK_CONTROLLER.set_scanning(true);
        crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_running();
        let youtube_result = crate::youtube::process_scheduled_sources(
            optimized_connection.as_ref(),
            shared_downloader,
            config.concurrent_limit.video,
            &config.paused_scan_platforms,
        )
        .await;
        TASK_CONTROLLER.set_scanning(false);
        crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
        // 外源（YouTube/抖音/TikTok）本轮扫描结果：稍后与 B 站源合并进「扫描完成」推送。
        let external_scan_results = match youtube_result {
            Ok(results) => results,
            Err(error) => {
                warn!(error = %error, "执行 YouTube 视频源扫描/下载失败");
                Vec::new()
            }
        };

        // 外源汇总口径：日志与「扫描完成」推送共用同一份计数，
        // 避免每轮日志只报 B 站源、看不出外源扫到了什么。
        let external_totals = ExternalScanTotals::from_results(&external_scan_results);

        // 重新初始化所有视频源（确保源初始化是幂等的）
        if let Err(e) = init_all_sources(&config, &optimized_connection).await {
            error!("重新初始化视频源失败: {}", e);
            // 即使初始化失败，也继续使用现有配置进行下载
        }

        // 扫描游标同时保存合集/收藏夹的轮转和自适应状态，必须先于源加载读取。
        let mut last_scanned_ids = match get_last_scanned_ids(&optimized_connection).await {
            Ok(ids) => ids,
            Err(e) => {
                warn!("获取最后扫描ID记录失败，将所有源视为旧源: {}", e);
                LastScannedIds::default()
            }
        };

        // 从数据库加载视频源，而不是从配置文件
        let enabled_sources = match load_video_sources_from_db(&config, &optimized_connection, &last_scanned_ids).await
        {
            Ok(sources) => sources,
            Err(e) => {
                error!("从数据库加载视频源失败: {}", e);
                continue;
            }
        };
        let strategy_candidate_count = enabled_sources
            .iter()
            .filter(|source| scan_strategy_applies_to(source.source_type))
            .count();
        if !scan_strategy_enabled(&config) && strategy_candidate_count >= 40 {
            warn!(
                "检测到 {} 个合集/收藏夹/投稿源，但扫描优化未启用；源多时建议在视频源页设置每轮扫描上限（可从 20~40 开始），否则容易触发 B站 -352 风控",
                strategy_candidate_count
            );
        }

        // 统计总的视频源数量（包括禁用的）
        let total_sources_count = match count_all_video_sources(&optimized_connection).await {
            Ok(count) => count,
            Err(e) => {
                warn!("统计视频源总数失败: {}", e);
                0
            }
        };

        let due_sources_count = enabled_sources.len();
        let enabled_sources_total = match count_enabled_video_sources(&optimized_connection).await {
            Ok(count) => count,
            Err(e) => {
                warn!("统计启用视频源数量失败: {}", e);
                due_sources_count
            }
        };
        let deferred_sources_count = enabled_sources_total.saturating_sub(due_sources_count);
        let disabled_sources_count = total_sources_count.saturating_sub(enabled_sources_total);

        // 外源（YouTube/抖音/TikTok）不在 `video_source` 表里，按平台分别统计。
        // 否则只挂外源的部署会看到「共 7 个视频源（启用: 0，禁用: 7）」，像是所有源都被禁用了。
        // 只报平台维度的数量，不列具体源名（源名在各自平台的扫描日志里已经有了）。
        let external_sources = bili_sync_entity::youtube_source::Entity::find()
            .all(optimized_connection.as_ref())
            .await
            .unwrap_or_default();
        let mut external_parts: Vec<String> = Vec::new();
        for (key, label) in [
            (crate::config::SCAN_PLATFORM_YOUTUBE, "YouTube"),
            (crate::config::SCAN_PLATFORM_DOUYIN, "抖音"),
            (crate::config::SCAN_PLATFORM_TIKTOK, "TikTok"),
        ] {
            let group: Vec<&bili_sync_entity::youtube_source::Model> = external_sources
                .iter()
                .filter(|source| crate::youtube::source_platform_label(source) == label)
                .collect();
            let paused_note = paused_platform_note(config.is_scan_platform_paused(key));
            if group.is_empty() {
                if paused_note.is_empty() {
                    external_parts.push(format!("{label} 0 个"));
                } else {
                    external_parts.push(format!("{label} 0 个（平台监控已暂停）"));
                }
                continue;
            }
            let enabled = group.iter().filter(|source| source.enabled).count();
            external_parts.push(format!(
                "{} {} 个（启用 {}，禁用 {}{}）",
                label,
                group.len(),
                enabled,
                group.len().saturating_sub(enabled),
                paused_note
            ));
        }

        if deferred_sources_count > 0 || disabled_sources_count > 0 || !external_sources.is_empty() {
            let external_part = external_parts.join("；");
            let bilibili_paused_note =
                paused_platform_note(config.is_scan_platform_paused(crate::config::SCAN_PLATFORM_BILIBILI));
            info!(
                "开始执行本轮视频下载任务：B站视频源 {} 个（启用 {}，暂缓 {}，禁用 {}{}）；{}",
                total_sources_count,
                due_sources_count,
                deferred_sources_count,
                disabled_sources_count,
                bilibili_paused_note,
                external_part
            );
        } else {
            info!("开始执行本轮视频下载任务，共 {} 个启用的视频源", due_sources_count);
        }

        // 扫描收集器：收集 B 站源扫描结果，稍后与外源结果合并后统一推送，
        // 保证「只挂外源」或「本轮没有启用 B 站源」的部署也能收到扫描完成通知。
        let mut scan_collector = ScanCollector::new();

        'inner: {
            // 平台监控开关：B站平台被暂停时，整轮跳过 B站源的扫描与下载（外源已在上面跑完）。
            if config.is_scan_platform_paused(crate::config::SCAN_PLATFORM_BILIBILI) {
                info!("B站平台监控已暂停，跳过 B站源扫描与下载");
                break 'inner;
            }
            // 如果没有启用的视频源，跳过扫描
            if due_sources_count == 0 {
                debug!("没有启用的视频源，跳过本轮扫描");
                break 'inner;
            }

            // 在开始扫描前再次检查是否暂停
            if TASK_CONTROLLER.is_paused() {
                debug!("扫描开始前检测到暂停信号，跳过本轮扫描");
                break 'inner;
            }

            // 标记扫描开始并重置取消令牌
            TASK_CONTROLLER.set_scanning(true);
            TASK_CONTROLLER.reset_cancellation_token().await;

            // 标记任务状态为运行中
            crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_running();

            match fetch_wbi_mixin_key_with_retry(&bili_client).await {
                Ok(Some(mixin_key)) => bilibili::set_global_mixin_key(mixin_key),
                Ok(_) => {
                    error!("获取B站签名信息失败：未能解析签名参数，等待下一轮执行");
                    // 扫描失败，标记扫描结束
                    TASK_CONTROLLER.set_scanning(false);
                    crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                    break 'inner;
                }
                Err(e) => {
                    if is_wbi_login_expired_error(&e) {
                        warn!("检测到登录状态过期或未登录，尝试自动刷新 Cookie 并重试...");
                        match bili_client.check_refresh().await {
                            Ok(()) => match fetch_wbi_mixin_key_with_retry(&bili_client).await {
                                Ok(Some(mixin_key)) => {
                                    info!("自动刷新 Cookie 成功，已恢复登录状态");
                                    bilibili::set_global_mixin_key(mixin_key);
                                }
                                Ok(_) => {
                                    error!("自动刷新 Cookie 后仍无法获取B站签名信息，等待下一轮执行");
                                    record_login_expired_warning(
                                        "自动刷新 Cookie 后仍无法恢复登录状态，请检查认证信息",
                                        Some(
                                            "自动刷新 Cookie 后仍无法获取B站签名信息，扫描已停止。请重新扫码登录或更新整套认证信息。",
                                        ),
                                    )
                                    .await;
                                    TASK_CONTROLLER.set_scanning(false);
                                    crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                                    break 'inner;
                                }
                                Err(retry_err) => {
                                    warn!("自动刷新 Cookie 失败或重试仍未登录: {:#}", retry_err);
                                    let notification_context =
                                        format!("自动刷新 Cookie 后重试仍未登录: {:#}", retry_err);
                                    record_login_expired_warning(
                                        LOGIN_EXPIRED_NOTIFICATION_MESSAGE,
                                        Some(notification_context.as_str()),
                                    )
                                    .await;
                                    TASK_CONTROLLER.set_scanning(false);
                                    crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                                    break 'inner;
                                }
                            },
                            Err(refresh_err) => {
                                warn!("检测到登录状态过期或未登录，自动刷新 Cookie 失败: {:#}", refresh_err);
                                let notification_context = format!("自动刷新 Cookie 失败: {:#}", refresh_err);
                                record_login_expired_warning(
                                    LOGIN_EXPIRED_NOTIFICATION_MESSAGE,
                                    Some(notification_context.as_str()),
                                )
                                .await;
                                TASK_CONTROLLER.set_scanning(false);
                                crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                                break 'inner;
                            }
                        }
                    } else {
                        let friendly_message = format_wbi_fetch_failure_message(&e);
                        error!("{}", friendly_message);

                        crate::api::handler::add_log_entry(
                            crate::api::handler::LogLevel::Error,
                            friendly_message,
                            Some(VIDEO_DOWNLOADER_LOG_TARGET.to_string()),
                        );

                        TASK_CONTROLLER.set_scanning(false);
                        crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                        break 'inner;
                    }
                }
            }

            // 获取/创建共享的下载器实例，避免每轮扫描重复启动 aria2
            let downloader_arc = if let Some(existing) = TASK_CONTROLLER.get_downloader().await {
                existing
            } else {
                let downloader = UnifiedDownloader::new_smart(bili_client.client.clone()).await;
                let arc = std::sync::Arc::new(downloader);
                TASK_CONTROLLER.set_downloader(Some(arc.clone())).await;
                arc
            };

            // 将视频源按新旧分组
            let mut grouping_last_scanned_ids = last_scanned_ids.clone();
            if scan_strategy_enabled(&config) {
                // 分批扫描依赖 last_scan_at 轮转，不能再用旧的顺序游标跳过 ID 较小的源。
                grouping_last_scanned_ids.last_processed_collection = None;
                grouping_last_scanned_ids.last_processed_favorite = None;
                grouping_last_scanned_ids.last_processed_submission = None;
            }
            let (new_sources, mut old_sources) =
                group_sources_by_new_old(enabled_sources.clone(), &grouping_last_scanned_ids);

            // 兜底：如果由于扫描进度记录导致本轮“没有任何可扫描源”，自动重置 last_processed_* 并改为扫描全部源。
            // 典型场景：用户在“新源优先扫描”阶段暂停/恢复，多次切换后 last_processed_* 被推进到较大的 ID，
            // 从而把较小 ID 的旧源都判定为“已处理过”而跳过，最终 old_sources.len() 变成 0。
            if new_sources.is_empty() && old_sources.is_empty() && !enabled_sources.is_empty() {
                warn!("扫描进度导致本轮无可扫描源，自动重置扫描进度并重新扫描全部源");
                last_scanned_ids.reset_all_processed_ids();
                if let Err(e) = update_last_scanned_ids(&optimized_connection, &last_scanned_ids).await {
                    warn!("重置扫描进度失败: {}", e);
                }

                old_sources = enabled_sources.clone();
                old_sources.sort_by_key(|s| s.id);
            }

            if !new_sources.is_empty() {
                info!("检测到 {} 个新添加的视频源，将优先纳入本轮扫描", new_sources.len());

                // 显示新源的详细信息
                for source in &new_sources {
                    let source_name = match &source.args {
                        crate::adapter::Args::Collection { .. } => "合集",
                        crate::adapter::Args::Favorite { .. } => "收藏夹",
                        crate::adapter::Args::Submission { .. } => "UP主投稿",
                        crate::adapter::Args::WatchLater => "稍后观看",
                        crate::adapter::Args::Bangumi { .. } => "番剧",
                        crate::adapter::Args::Pugv { .. } => "课程",
                        crate::adapter::Args::Manga { .. } => "漫画",
                    };
                    debug!("  - {} (ID: {})", source_name, source.id);
                }
            } else {
                info!("未检测到新添加的视频源，本轮候选旧源 {} 个", old_sources.len());
            }

            let ordered_sources = if scan_strategy_enabled(&config) {
                let selection =
                    select_sources_for_round(new_sources, old_sources, config.submission_scan_strategy.batch_size);
                info!(
                    "B站源扫描策略生效：本轮扫描 {}/{} 个合集/收藏夹/投稿源（每轮上限: {}，自适应: {}）",
                    selection.eligible_selected,
                    selection.eligible_total,
                    if config.submission_scan_strategy.batch_size == 0 {
                        "不限".to_string()
                    } else {
                        config.submission_scan_strategy.batch_size.to_string()
                    },
                    config.submission_scan_strategy.adaptive_enabled
                );
                selection.sources
            } else {
                [new_sources, old_sources].concat()
            };

            // 初始化ID记录器
            let mut max_id_recorder = MaxIdRecorder::new();

            let mut processed_sources = 0;
            let mut sources_with_new_content = 0;
            let mut is_first_source = true;
            let mut last_successful_source: Option<&VideoSourceWithId> = None; // 记录上一个成功处理的源
            let mut is_interrupted = false; // 标记是否因风控等原因中断

            // 定期同步相关变量
            let mut _videos_since_last_sync = 0; // 自上次同步以来处理的视频数（保留以备将来使用）

            for (source_index, source) in ordered_sources.iter().enumerate() {
                let args = &source.args;
                let path = &source.path;

                info!(
                    "开始扫描第 {}/{} 个视频源：{}（ID: {}，路径: {}，上次扫描: {}）",
                    source_index + 1,
                    ordered_sources.len(),
                    source_type_label(source.source_type),
                    source.id,
                    source.path.display(),
                    source.last_scan_at.as_deref().unwrap_or("从未")
                );

                // 在开始扫描当前源之前，保存上一个成功处理的源ID
                if let Some(prev_source) = last_successful_source {
                    max_id_recorder.record(prev_source.source_type, prev_source.id);
                    max_id_recorder.merge_into(&mut last_scanned_ids);

                    if let Err(e) = update_last_scanned_ids(&optimized_connection, &last_scanned_ids).await {
                        warn!("保存扫描进度失败 (源ID: {}): {}", prev_source.id, e);
                    } else {
                        debug!(
                            "已保存扫描进度 (源ID: {}, 类型: {:?})",
                            prev_source.id, prev_source.source_type
                        );
                    }
                }

                // 在处理每个视频源前检查是否暂停
                if TASK_CONTROLLER.is_paused() {
                    debug!("在处理视频源时检测到暂停信号，停止当前轮次扫描");
                    // 重要：暂停时必须重置扫描状态
                    TASK_CONTROLLER.set_scanning(false);
                    crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();
                    // 用户暂停不属于“风控中断”。这里不设置 is_interrupted，
                    // 让本轮结束时仍会重置 last_processed_id，避免下一轮出现“视频源数量=0”无法继续扫描的问题。
                    break;
                }

                // 扫描期间用户可能删除了这个源（删除任务要等本轮结束后才执行，或直删略晚于快照）。
                // 处理前重查源行是否还在：已被删除就跳过，绝不能继续走 video_source_from / upsert
                // 把已删源重新写回数据库。
                match crate::api::handler::delete_video_source_record_exists(
                    optimized_connection.as_ref(),
                    source_type_storage_key(source.source_type),
                    source.id,
                )
                .await
                {
                    Ok(true) => {}
                    Ok(false) => {
                        info!(
                            "视频源「{}」(ID: {}) 已在扫描期间被删除，跳过本轮扫描",
                            source_type_label(source.source_type),
                            source.id
                        );
                        continue;
                    }
                    Err(e) => {
                        warn!(
                            "检查视频源「{}」(ID: {}) 是否存在失败，继续尝试扫描: {:#}",
                            source_type_label(source.source_type),
                            source.id,
                            e
                        );
                    }
                }

                // 视频源间延迟处理（第一个源不延迟）
                if !is_first_source {
                    let delay_seconds = match args {
                        crate::adapter::Args::Submission { .. } => {
                            // UP主投稿使用特殊延迟
                            config.submission_risk_control.submission_source_delay_seconds
                        }
                        _ => {
                            // 其他源使用通用延迟
                            config.submission_risk_control.source_delay_seconds
                        }
                    };

                    if delay_seconds > 0 {
                        let source_type = match args {
                            crate::adapter::Args::Submission { .. } => "UP主投稿",
                            crate::adapter::Args::Favorite { .. } => "收藏夹",
                            crate::adapter::Args::Collection { .. } => "合集",
                            crate::adapter::Args::WatchLater => "稍后再看",
                            crate::adapter::Args::Bangumi { .. } => "番剧",
                            crate::adapter::Args::Pugv { .. } => "课程",
                            crate::adapter::Args::Manga { .. } => "漫画",
                        };

                        info!("处理下一个{}前延迟 {} 秒，避免触发风控...", source_type, delay_seconds);
                        tokio::time::sleep(tokio::time::Duration::from_secs(delay_seconds)).await;
                    }
                }
                is_first_source = false;

                // 记录源ID
                max_id_recorder.record(source.source_type, source.id);

                // 获取全局取消令牌，用于下载任务控制
                let cancellation_token = TASK_CONTROLLER.get_cancellation_token().await;

                // 在处理视频源前记录到收集器
                if let Ok((video_source, _)) =
                    crate::adapter::video_source_from(args, path, &bili_client, &optimized_connection, None).await
                {
                    scan_collector.start_source(&video_source);
                }

                match process_video_source(
                    args,
                    &bili_client,
                    path,
                    &optimized_connection,
                    &downloader_arc,
                    cancellation_token,
                )
                .await
                {
                    Ok((new_video_count, new_videos)) => {
                        processed_sources += 1;

                        // 成功处理后，记录为上一个成功的源（不立即保存，等下次循环再保存）
                        last_successful_source = Some(source);

                        // 添加调试日志来跟踪new_videos数据传递
                        debug!(
                            "扫描完成 - new_video_count: {}, new_videos.len(): {}",
                            new_video_count,
                            new_videos.len()
                        );

                        if new_video_count > 0 {
                            sources_with_new_content += 1;
                        }

                        if scan_strategy_enabled(&config) {
                            match source.source_type {
                                SourceType::Submission => {
                                    if let Err(e) = update_submission_scan_state_success(
                                        &optimized_connection,
                                        source.id,
                                        new_video_count,
                                        &config,
                                    )
                                    .await
                                    {
                                        warn!("更新投稿源扫描状态失败 (ID: {}): {}", source.id, e);
                                    }
                                }
                                SourceType::Collection | SourceType::Favorite => {
                                    update_collection_or_favorite_scan_state(
                                        &mut last_scanned_ids,
                                        source,
                                        Some(new_video_count),
                                        false,
                                        &config,
                                    );
                                }
                                _ => {}
                            }
                        }

                        // 检查是否有新视频信息需要添加到收集器（修复：同时检查数量和向量）
                        if !new_videos.is_empty() {
                            // 获取待删除的视频ID列表，避免把正在删除中的视频重复加入通知收集器
                            let pending_delete_video_ids =
                                crate::task::VIDEO_DELETE_TASK_QUEUE.get_pending_video_ids().await;

                            // 过滤掉待删除队列中的视频
                            let filtered_videos: Vec<_> = new_videos
                                .into_iter()
                                .filter(|video| {
                                    // 如果视频有ID，检查是否在删除队列中
                                    if let Some(video_id) = video.video_id {
                                        let is_pending_delete = pending_delete_video_ids.contains(&video_id);
                                        if is_pending_delete {
                                            debug!("过滤掉待删除中的视频: {} (ID: {})", video.title, video_id);
                                        }
                                        !is_pending_delete
                                    } else {
                                        // 如果没有video_id，保留该视频
                                        true
                                    }
                                })
                                .collect();

                            let filtered_count = filtered_videos.len();
                            let original_count = new_video_count;
                            if filtered_count < original_count {
                                info!(
                                    "过滤待删除中的视频: 原始 {} 个，过滤后 {} 个",
                                    original_count, filtered_count
                                );
                            }

                            if !filtered_videos.is_empty() {
                                if let Ok((video_source, _)) = crate::adapter::video_source_from(
                                    args,
                                    path,
                                    &bili_client,
                                    &optimized_connection,
                                    None,
                                )
                                .await
                                {
                                    debug!(
                                        "向scan_collector添加 {} 个新视频信息（已过滤待删除中的视频）",
                                        filtered_videos.len()
                                    );
                                    scan_collector.add_new_videos(&video_source, filtered_videos);
                                } else {
                                    warn!("无法获取视频源信息，跳过添加新视频到收集器");
                                }
                            } else {
                                debug!("所有新视频都在删除队列中，跳过推送通知");
                            }
                        } else if new_video_count > 0 {
                            warn!("发现不一致：new_video_count={} 但 new_videos 为空", new_video_count);
                        }

                        // 更新处理的视频计数
                        if new_video_count > 0 {
                            _videos_since_last_sync += new_video_count as u32;
                        }

                        // mmap自动处理数据持久化，不需要手动同步
                    }
                    Err(e) => {
                        let classified_error = crate::error::ErrorClassifier::classify_error(&e);

                        match try_disable_empty_watch_later_source(&optimized_connection, source, &e).await {
                            Ok(Some(source_name)) => {
                                processed_sources += 1;
                                last_successful_source = Some(source);
                                notify_video_sources_changed();
                                info!("检测到空的稍后再看源「{}」，已自动停用该源", source_name);
                                send_source_status_notification(
                                    "视频源自动停用",
                                    &format!("{}源已自动停用", source_name),
                                    Some("检测到该源当前没有任何视频，已自动停用该源。后续如需继续同步，请在源管理中手动重新启用。"),
                                )
                                .await;
                                continue;
                            }
                            Ok(None) => {}
                            Err(disable_err) => {
                                warn!("自动停用空的稍后再看源失败 (ID: {}): {}", source.id, disable_err);
                            }
                        }

                        match try_disable_cancelled_submission_source(&optimized_connection, &bili_client, source, &e)
                            .await
                        {
                            Ok(Some((source_name, disable_reason))) => {
                                processed_sources += 1;
                                last_successful_source = Some(source);
                                notify_video_sources_changed();
                                info!(
                                    "检测到不可扫描UP主投稿源「{}」（{}），已自动停用该源",
                                    source_name, disable_reason
                                );
                                let notification_context =
                                    format!("检测到账号已注销、已封禁或无视频投稿（{}）。", disable_reason);
                                send_source_status_notification(
                                    "视频源自动停用",
                                    &format!("UP主投稿源「{}」已自动停用", source_name),
                                    Some(notification_context.as_str()),
                                )
                                .await;
                                continue;
                            }
                            Ok(None) => {}
                            Err(disable_err) => {
                                warn!("自动停用不可扫描UP主投稿源失败 (ID: {}): {}", source.id, disable_err);
                            }
                        }

                        match try_disable_invalid_collection_source(&optimized_connection, source, &e).await {
                            Ok(Some((source_name, disable_reason))) => {
                                processed_sources += 1;
                                last_successful_source = Some(source);
                                notify_video_sources_changed();
                                info!(
                                    "检测到不可扫描合集源「{}」（{}），已自动停用该源",
                                    source_name, disable_reason
                                );
                                send_source_status_notification(
                                    "视频源自动停用",
                                    &format!("合集源「{}」已自动停用", source_name),
                                    Some("检测到合集已被删除、隐藏或已不存在。"),
                                )
                                .await;
                                continue;
                            }
                            Ok(None) => {}
                            Err(disable_err) => {
                                warn!("自动停用不可扫描合集源失败 (ID: {}): {}", source.id, disable_err);
                            }
                        }

                        if scan_strategy_enabled(&config) {
                            let is_risk_control = classified_error.error_type == crate::error::ErrorType::RiskControl;
                            match source.source_type {
                                SourceType::Submission => {
                                    if let Err(err) = update_submission_scan_state_error(
                                        &optimized_connection,
                                        source.id,
                                        is_risk_control,
                                        &config,
                                    )
                                    .await
                                    {
                                        warn!("更新投稿源扫描状态失败 (ID: {}): {}", source.id, err);
                                    }
                                }
                                SourceType::Collection | SourceType::Favorite => {
                                    update_collection_or_favorite_scan_state(
                                        &mut last_scanned_ids,
                                        source,
                                        None,
                                        is_risk_control,
                                        &config,
                                    );
                                }
                                _ => {}
                            }
                        }
                        if classified_error.error_type == crate::error::ErrorType::RiskControl {
                            error!(
                                "检测到风控，停止所有后续视频源的扫描: {}（触发源 ID: {}，类型: {}，路径: {}）",
                                classified_error.message,
                                source.id,
                                source_type_label(source.source_type),
                                source.path.display()
                            );
                            info!(
                                "触发风控的源(ID: {}, 类型: {}, 路径: {})未完成处理，下一轮会按最久未扫描优先重新排队",
                                source.id,
                                source_type_label(source.source_type),
                                source.path.display()
                            );
                            is_interrupted = true;
                            break; // 跳出循环，停止处理剩余的视频源
                        }

                        if source.source_type == SourceType::Submission
                            && matches!(
                                classified_error.error_type,
                                crate::error::ErrorType::Timeout | crate::error::ErrorType::Network
                            )
                        {
                            warn!(
                                "投稿源处理遇到可重试的网络问题 (ID: {}): {}",
                                source.id, classified_error.message
                            );
                            debug!("投稿源原始错误详情 (ID: {}): {:#}", source.id, e);
                        } else {
                            error!("处理过程遇到错误：{:#}", e);
                        }
                    }
                }
            }

            // 标记扫描结束
            TASK_CONTROLLER.set_scanning(false);

            // 保存最后一个成功处理的源ID和本轮合集/收藏夹扫描状态
            if let Some(final_source) = last_successful_source {
                max_id_recorder.record(final_source.source_type, final_source.id);
                max_id_recorder.merge_into(&mut last_scanned_ids);

                // 如果没有被中断，说明扫描完了所有源，需要重置last_processed_id以实现循环
                if !is_interrupted {
                    debug!("本轮扫描完成所有源，重置处理ID以便下次从头开始循环");
                    last_scanned_ids.reset_all_processed_ids();
                }
            }

            if let Err(e) = update_last_scanned_ids(&optimized_connection, &last_scanned_ids).await {
                warn!("保存本轮扫描进度失败: {}", e);
            } else {
                debug!("已保存本轮扫描进度");
            }

            debug!("扫描完成，所有进度已保存");

            // mmap自动处理数据持久化，不需要手动同步

            // B 站源与外源共用一份汇总：本轮日志里的源数量、有新内容的源数量
            // 都与后面的「扫描完成」推送口径一致，不再出现「日志说均无新内容、
            // 实际外源已经扫到并下载了新作品」的矛盾。
            let scanned_source_total = processed_sources + external_totals.sources;
            let sources_with_new_content_total = sources_with_new_content + external_totals.sources_with_new_content;

            info!(
                "本轮扫描完成 - 视频源数量: {}（{}），新增作品: {}",
                ordered_sources.len() + external_totals.sources,
                external_totals.source_breakdown(ordered_sources.len()),
                external_totals.new_video_breakdown(scan_collector.total_new_videos())
            );

            // 标记任务状态为结束
            crate::utils::task_notifier::TASK_STATUS_NOTIFIER.set_finished();

            if processed_sources == ordered_sources.len() {
                if sources_with_new_content_total > 0 {
                    info!(
                        "本轮任务执行完毕，成功扫描 {} 个视频源，其中 {} 个源有新内容",
                        scanned_source_total, sources_with_new_content_total
                    );
                } else {
                    info!(
                        "本轮任务执行完毕，成功扫描 {} 个视频源（均无新内容）",
                        scanned_source_total
                    );
                }
            } else if processed_sources > 0 {
                if sources_with_new_content_total > 0 {
                    info!(
                        "本轮任务执行完毕，成功扫描 {} 个视频源（其中 {} 个有新内容），{} 个源处理失败",
                        scanned_source_total,
                        sources_with_new_content_total,
                        ordered_sources.len() - processed_sources
                    );
                } else {
                    info!(
                        "本轮任务执行完毕，成功扫描 {} 个视频源（均无新内容），{} 个源处理失败",
                        scanned_source_total,
                        ordered_sources.len() - processed_sources
                    );
                }
            } else if external_totals.sources > 0 {
                warn!(
                    "本轮任务执行完毕，B站 {} 个视频源均处理失败（{} 本轮扫描成功，详情见扫描推送）",
                    ordered_sources.len(),
                    external_totals.platform_breakdown()
                );
            } else {
                warn!("本轮任务执行完毕，所有 {} 个视频源均处理失败", ordered_sources.len());
            }
        }

        // 生成扫描摘要并发送推送通知：外源结果与 B 站源合并，
        // 推送门槛（最少新增视频数）也按合并后的总数判断。
        let mut scan_summary = scan_collector.generate_summary();
        scan_summary.total_sources += external_totals.sources;
        scan_summary.total_new_videos += external_totals.new_videos;
        scan_summary.source_results.extend(external_scan_results);
        if let Err(e) = crate::utils::notification::send_scan_notification(scan_summary).await {
            warn!("发送扫描完成推送失败: {}", e);
        }

        // ========== 扫描后处理阶段 ==========
        // 扫描完成，刷新所有缓冲的日志到文件
        file_logger::flush_file_logger();
        // 只在未暂停时处理后续任务
        if !TASK_CONTROLLER.is_paused() {
            // 安全时机：扫描任务已完成，处理暂存的删除任务
            if let Err(e) = crate::task::process_delete_tasks(connection.clone()).await {
                error!("处理删除任务队列失败: {:#}", e);
            }

            // 处理暂存的视频删除任务
            if let Err(e) = crate::task::process_video_delete_tasks(connection.clone()).await {
                error!("处理视频删除任务队列失败: {:#}", e);
            }

            // 处理暂存的添加任务
            if let Err(e) = crate::task::process_add_tasks(connection.clone()).await {
                error!("处理添加任务队列失败: {:#}", e);
            }

            // 处理暂存的配置任务
            if let Err(e) = crate::task::process_config_tasks(connection.clone()).await {
                error!("处理配置任务队列失败: {:#}", e);
            }

            if let Err(e) = crate::task::process_refresh_danmaku_tasks(connection.clone()).await {
                error!("处理弹幕刷新任务队列失败: {:#}", e);
            }

            if let Err(e) = crate::task::process_ai_rename_history_tasks(connection.clone()).await {
                error!("处理 AI 批量重命名任务队列失败: {:#}", e);
            }

            // mmap自动处理数据持久化，不需要手动同步
        } else {
            debug!("任务已暂停，跳过后处理阶段");
        }

        // 扫描后处理（含删除队列）已经结束，整轮扫描活动到此为止；
        // 必须在这里释放，后面的等待阶段要允许新的删除请求直接处理/立即入队。
        drop(round_active_guard);

        if TASK_CONTROLLER.take_just_resumed() {
            info!("检测到任务刷新信号，跳过等待并立即开始新一轮扫描");
            continue;
        }

        // ========== 等待阶段 ==========
        // 安全时机：扫描任务已完成，可以安全地检测配置更新并决定是否立即开始下一轮
        // 智能等待：支持配置更新的间隔等待
        // 重要：只在扫描任务完成后才检测配置更新，确保不会中断正在进行的扫描
        let wait_interval = config.interval;
        let check_frequency = 5; // 每5秒检查一次配置是否更新
        let mut remaining_time = wait_interval;

        info!("本轮扫描任务已完成，开始等待 {} 秒后进行下一轮扫描", wait_interval);

        while remaining_time > 0 {
            // 检查是否暂停
            if TASK_CONTROLLER.is_paused() {
                debug!("等待期间检测到暂停信号，等待恢复...");
                TASK_CONTROLLER.wait_if_paused().await;

                // 检查是否刚刚恢复，如果是则立即开始新扫描
                if TASK_CONTROLLER.take_just_resumed() {
                    info!("任务恢复，立即开始新一轮扫描");
                    break; // 跳出等待循环，立即开始新扫描
                }

                info!("等待期间暂停任务已恢复，继续等待");
                continue; // 暂停期间不计入等待时间
            }

            let sleep_duration = remaining_time.min(check_frequency);
            let woke_by_signal = TASK_CONTROLLER
                .wait_for_scan_signal_or_timeout(tokio::time::Duration::from_secs(sleep_duration))
                .await;
            if !woke_by_signal {
                remaining_time = remaining_time.saturating_sub(sleep_duration);
            }

            // 检查是否刚刚恢复，如果是则立即开始新扫描
            if TASK_CONTROLLER.take_just_resumed() {
                info!("检测到任务恢复信号，立即开始新一轮扫描");
                break; // 跳出等待循环，立即开始新扫描
            }

            // 检查配置是否更新了（通过比较interval值）
            let current_config = crate::config::reload_config();
            if current_config.interval != wait_interval {
                info!(
                    "检测到扫描间隔时间配置更新：{} -> {} 秒，等待本轮结束后立即开始下一轮扫描",
                    wait_interval, current_config.interval
                );
                break; // 配置更新了，立即开始下一轮
            }

            // 显示剩余等待时间（只在较长等待时显示）
            if remaining_time > 0 && remaining_time.is_multiple_of(30) && remaining_time >= 30 {
                debug!("距离下一轮扫描还有 {} 秒", remaining_time);
            }
        }
    }
}

/// 平台监控总览日志里追加的暂停说明；未暂停时返回空串，保持原有日志格式不变。
fn paused_platform_note(paused: bool) -> &'static str {
    if paused {
        "，平台监控已暂停"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::notification::NewVideoInfo;
    use bili_sync_migration::MigratorTrait;
    use sea_orm::sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
    use sea_orm::SqlxSqliteConnector;
    use std::fs;

    #[test]
    fn paused_platform_note_only_marks_paused_platforms() {
        assert_eq!(paused_platform_note(true), "，平台监控已暂停");
        assert_eq!(paused_platform_note(false), "");
    }

    async fn create_test_db(prefix: &str) -> DatabaseConnection {
        let mut dir = std::env::temp_dir();
        dir.push(format!("bili-sync-watch-later-{}-{}", prefix, uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("应能创建临时数据库目录");
        let db_path = dir.join("data.sqlite");

        let options = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("应能连接测试数据库");
        let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);

        bili_sync_migration::Migrator::up(&db, None)
            .await
            .expect("应能完成测试数据库迁移");
        db
    }

    fn test_source(id: i32, source_type: SourceType, last_scan_at: Option<&str>) -> VideoSourceWithId {
        let args = match source_type {
            SourceType::Collection => Args::Collection {
                collection_item: CollectionItem {
                    mid: "1".to_string(),
                    sid: id.to_string(),
                    collection_type: CollectionType::Season,
                },
            },
            SourceType::Favorite => Args::Favorite { fid: id.to_string() },
            SourceType::Submission => Args::Submission {
                upper_id: id.to_string(),
            },
            SourceType::WatchLater => Args::WatchLater,
            SourceType::Bangumi | SourceType::Pugv | SourceType::Manga => {
                panic!("测试辅助函数仅覆盖合集、收藏夹、投稿和稍后再看")
            }
        };

        VideoSourceWithId {
            id,
            args,
            path: PathBuf::from(format!("/tmp/test-source-{id}")),
            source_type,
            last_scan_at: last_scan_at.map(str::to_string),
        }
    }

    #[test]
    fn round_selection_caps_collections_favorites_and_submissions_together() {
        let old_sources = vec![
            test_source(1, SourceType::Collection, Some("2026-11-01 10:00:00")),
            test_source(2, SourceType::Collection, Some("2026-10-30 10:00:00")),
            test_source(1, SourceType::Favorite, Some("2026-10-31 10:00:00")),
            test_source(1, SourceType::Submission, Some("2026-11-02 10:00:00")),
            test_source(1, SourceType::WatchLater, None),
        ];

        let selection = select_sources_for_round(Vec::new(), old_sources, 3);
        let selected_types_and_ids = selection
            .sources
            .iter()
            .map(|source| (source.source_type, source.id))
            .collect::<Vec<_>>();

        assert_eq!(selection.eligible_total, 4);
        assert_eq!(selection.eligible_selected, 3);
        assert_eq!(
            selected_types_and_ids,
            vec![
                (SourceType::Collection, 2),
                (SourceType::Favorite, 1),
                (SourceType::Collection, 1),
                (SourceType::WatchLater, 1),
            ]
        );
    }

    #[test]
    fn round_selection_keeps_new_sources_ahead_of_older_ones() {
        let new_sources = vec![test_source(99, SourceType::Collection, None)];
        let old_sources = vec![
            test_source(1, SourceType::Collection, Some("2026-10-01 10:00:00")),
            test_source(2, SourceType::Collection, Some("2026-10-02 10:00:00")),
        ];

        let selection = select_sources_for_round(new_sources, old_sources, 2);
        let selected_ids = selection.sources.iter().map(|source| source.id).collect::<Vec<_>>();

        assert_eq!(selected_ids, vec![99, 1]);
    }

    #[test]
    fn collection_scan_state_updates_rotation_timestamp_and_backoff() {
        let mut config = Config::default();
        config.submission_scan_strategy.batch_size = 1;
        let source = test_source(12, SourceType::Collection, None);
        let mut last_scanned_ids = LastScannedIds::default();

        update_collection_or_favorite_scan_state(&mut last_scanned_ids, &source, Some(0), false, &config);
        let success_state = last_scanned_ids
            .source_scan_state(SourceType::Collection, 12)
            .expect("成功扫描后应写入状态");
        assert!(success_state.last_scan_at.is_some());
        assert!(success_state.next_scan_at.is_some());
        assert_eq!(success_state.no_update_streak, 1);

        update_collection_or_favorite_scan_state(&mut last_scanned_ids, &source, None, true, &config);
        let risk_state = last_scanned_ids
            .source_scan_state(SourceType::Collection, 12)
            .expect("风控后应保留状态");
        assert!(risk_state.last_scan_at.is_some());
        assert!(risk_state.next_scan_at.is_some());
    }

    /// 每轮扫描日志与「扫描完成」推送共用外源汇总：源数量、有新内容的源数量、
    /// 新增作品数量都必须覆盖外源，否则日志会出现「均无新内容」的假象。
    #[test]
    fn external_scan_totals_cover_all_platforms_for_round_summary() {
        let video = |title: &str, url: &str| NewVideoInfo {
            title: title.to_string(),
            bvid: "7687945613371288975".to_string(),
            pubtime: Some("20260921".to_string()),
            episode_number: None,
            video_id: None,
            url: Some(url.to_string()),
        };
        let results = vec![
            SourceScanResult {
                source_type: "抖音".to_string(),
                source_name: "001".to_string(),
                new_videos: vec![
                    video("小肚小肚", "https://www.douyin.com/video/1"),
                    video("你饿不饿", "https://www.douyin.com/video/2"),
                ],
            },
            SourceScanResult {
                source_type: "YouTube".to_string(),
                source_name: "HDR VISION".to_string(),
                new_videos: Vec::new(),
            },
            SourceScanResult {
                source_type: "抖音".to_string(),
                source_name: "开心蛙蛙".to_string(),
                new_videos: vec![video("第三批", "https://www.douyin.com/video/3")],
            },
        ];

        let totals = ExternalScanTotals::from_results(&results);
        assert_eq!(totals.sources, 3, "外源数量应包含没有新作品的源");
        assert_eq!(totals.new_videos, 3, "新增作品数量应覆盖所有外源");
        assert_eq!(totals.sources_with_new_content, 2, "两个抖音源都有新作品");
        // 日志里必须写平台名，不能写成笼统的「外源」。
        assert_eq!(totals.source_breakdown(15), "B站 15 + 抖音 2 + YouTube 1");
        assert_eq!(totals.platform_breakdown(), "抖音 2、YouTube 1");
        // 只有外源有新增时，B 站不占位。
        assert_eq!(totals.new_video_breakdown(0), "抖音 3 个");
        // B 站有新增时要一起列出来，否则日志会出现「新增作品: 无」却真的新增了的假象。
        assert_eq!(totals.new_video_breakdown(1), "B站 1 个、抖音 3 个");
        assert_eq!(totals.new_video_breakdown(2), "B站 2 个、抖音 3 个");

        let empty = ExternalScanTotals::from_results(&[]);
        assert_eq!(empty.sources, 0, "没有外源时应为 0");
        assert_eq!(empty.source_breakdown(15), "B站 15", "没有外源时只写 B 站");
        assert_eq!(empty.new_video_breakdown(0), "无", "整轮没有新增时写「无」");
        assert_eq!(empty.new_video_breakdown(1), "B站 1 个", "只有 B 站有新增时写 B 站");
    }

    #[test]
    fn wbi_login_expired_error_detects_bilibili_login_errors() {
        assert!(is_wbi_login_expired_error(&anyhow::anyhow!(
            "Bilibili api error, status code: -101"
        )));
        assert!(is_wbi_login_expired_error(&anyhow::anyhow!("账号未登录")));
    }

    #[test]
    fn wbi_login_expired_error_detects_missing_credential() {
        assert!(is_wbi_login_expired_error(&anyhow::anyhow!("no credential found")));
    }

    #[test]
    fn credential_refresh_transient_error_detects_network_failures() {
        assert!(is_credential_refresh_transient_error(&anyhow::anyhow!(
            "请求B站 Cookie 刷新 csrf 页面失败: error sending request: client error (Connect): tcp connect error: Address not available (os error 99)"
        )));
        assert!(!is_credential_refresh_transient_error(&anyhow::anyhow!(
            "Bilibili api error, status code: -101"
        )));
    }

    #[test]
    fn daily_credential_refresh_runs_at_next_one_am() {
        let before_one = NaiveDate::from_ymd_opt(2026, 5, 12)
            .unwrap()
            .and_hms_opt(0, 30, 0)
            .unwrap();
        let after_one = NaiveDate::from_ymd_opt(2026, 5, 12)
            .unwrap()
            .and_hms_opt(1, 30, 0)
            .unwrap();

        assert_eq!(
            next_daily_credential_refresh_after(before_one),
            NaiveDate::from_ymd_opt(2026, 5, 12)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap()
        );
        assert_eq!(
            next_daily_credential_refresh_after(after_one),
            NaiveDate::from_ymd_opt(2026, 5, 13)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap()
        );
    }

    async fn insert_test_watch_later(db: &DatabaseConnection, id: i32, enabled: bool) {
        entities::watch_later::ActiveModel {
            id: Set(id),
            path: Set(format!("/tmp/watch-later-{id}")),
            created_at: Set("2026-03-30 00:00:00".to_string()),
            latest_row_at: Set("2026-03-30 00:00:00".to_string()),
            enabled: Set(enabled),
            scan_deleted_videos: Set(false),
            scan_deleted_videos_once: Set(false),
            filter_option: Set(None),
            keyword_filters: Set(None),
            keyword_filter_mode: Set(None),
            blacklist_keywords: Set(None),
            whitelist_keywords: Set(None),
            keyword_case_sensitive: Set(false),
            min_duration_seconds: Set(None),
            max_duration_seconds: Set(None),
            published_after: Set(None),
            published_before: Set(None),
            audio_only: Set(false),
            audio_only_m4a_only: Set(false),
            flat_folder: Set(false),
            split_chapters_after_download: Set(false),
            download_charge_videos: Set(true),
            download_danmaku: Set(true),
            download_subtitle: Set(true),
            download_ai_subtitle: Set(true),
            ai_subtitle_language: Set("zh-CN".to_string()),
            ai_rename: Set(false),
            ai_rename_video_prompt: Set(String::new()),
            ai_rename_audio_prompt: Set(String::new()),
            ai_rename_enable_multi_page: Set(false),
            ai_rename_enable_collection: Set(false),
            ai_rename_enable_bangumi: Set(false),
            ai_rename_rename_parent_dir: Set(false),
        }
        .insert(db)
        .await
        .expect("应能插入测试稍后再看源");
    }

    #[tokio::test]
    async fn disable_empty_watch_later_source_turns_off_source() {
        let db = create_test_db("disable-empty-watch-later").await;
        insert_test_watch_later(&db, 1, true).await;

        let source = VideoSourceWithId {
            id: 1,
            args: Args::WatchLater,
            path: PathBuf::from("/tmp/watch-later-1"),
            source_type: SourceType::WatchLater,
            last_scan_at: None,
        };
        let err = anyhow::anyhow!("No videos found in watch later list");

        let disabled_name = try_disable_empty_watch_later_source(&db, &source, &err)
            .await
            .expect("应能执行自动停用逻辑");

        assert_eq!(disabled_name.as_deref(), Some("稍后再看"));

        let model = entities::watch_later::Entity::find_by_id(1)
            .one(&db)
            .await
            .expect("应能读取稍后再看源")
            .expect("稍后再看源应存在");
        assert!(!model.enabled, "空的稍后再看源应被自动停用");
    }
}
