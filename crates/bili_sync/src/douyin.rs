//! 抖音作者作品源。
//!
//! 作者枚举、作品详情、视频/图文媒体解析、弹幕和抖音侧 Cookie 均由本模块处理；
//! 实际文件传输仍复用项目的 `UnifiedDownloader`，不另建一套下载器。

use std::collections::{HashMap, HashSet};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering as AtomicOrdering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use axum::extract::{Json, Query};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{debug, info, warn};
use uuid::Uuid;

use bili_sync_entity::youtube_source;

use crate::api::response::{SubmissionVideoInfo, SubmissionVideosResponse};
use crate::api::wrapper::{ApiError, ApiResponse};
use crate::bilibili::{DanmakuElem, DanmakuWriter, FilterOption, PageInfo as BiliPageInfo, VideoQuality};
use crate::config::CONFIG_DIR;
use crate::douyin_sign;
use crate::external_media::{ExternalImageSlide, ExternalMediaFormat, ExternalMediaMetadata};
use crate::unified_downloader::UnifiedDownloader;
use crate::youtube::{YouTubeLoginResponse, YouTubeSearchResponse, YouTubeSearchResult};

const DOUYIN_POST_API: &str = "https://www.douyin.com/aweme/v1/web/aweme/post/";
/// 图集作品里图片段的固定展示时长（秒）。
const SLIDESHOW_SECONDS_PER_IMAGE: u64 = 3;
const DOUYIN_DETAIL_API: &str = "https://www.douyin.com/aweme/v1/web/aweme/detail/";
const DOUYIN_PLAY_API: &str = "https://www.douyin.com/aweme/v1/play/";
const DOUYIN_DANMAKU_API: &str = "https://www.douyin.com/aweme/v1/web/danmaku/get_v2/";
// `/search/<keyword>?type=user` 当前实际请求这个用户搜索接口。
// `general/search/single` 是“综合”标签接口，用 `aweme_user_web` 强行请求会被
// 抖音返回 `verify_check`，这也是此前所有作者关键词都搜索失败的根因。
const DOUYIN_USER_SEARCH_API: &str = "https://www.douyin.com/aweme/v1/web/discover/search/";
const DOUYIN_GENERAL_SEARCH_API: &str = "https://www.douyin.com/aweme/v1/web/general/search/single/";
const DOUYIN_PROFILE_SELF_API: &str = "https://www.douyin.com/aweme/v1/web/user/profile/self/";
const DOUYIN_PROFILE_OTHER_API: &str = "https://www.douyin.com/aweme/v1/web/user/profile/other/";
const DOUYIN_FOLLOWING_API: &str = "https://www.douyin.com/aweme/v1/web/user/following/list/";
const DOUYIN_FAVORITE_API: &str = "https://www.douyin.com/aweme/v1/web/aweme/favorite/";
const DOUYIN_COLLECTIONS_API: &str = "https://www.douyin.com/aweme/v1/web/collects/list/";
// 移动端收藏夹接口：无需登录即可匿名读取任意用户的公开收藏夹。
// 网页版 collects/list 只返回当前登录账号自己的收藏夹并忽略他人 uid 参数，
// 移动端（aweme.snssdk.com）携带 sec_owner_user_id + 设备参数即可读取他人公开收藏夹。
const DOUYIN_MOBILE_COLLECTS_API: &str = "https://aweme.snssdk.com/aweme/v1/collects/list/";
const DOUYIN_MOBILE_COLLECTION_VIDEOS_API: &str = "https://aweme.snssdk.com/aweme/v1/collects/video/list/";
// 移动端用户资料接口：携带登录 Cookie 可读取任意用户的数字 uid（日常接口需要 to_uid）。
const DOUYIN_MOBILE_PROFILE_API: &str = "https://aweme.snssdk.com/aweme/v1/user/profile/other/";
// 移动端日常（story）接口：UP 的「日常」作品仅在抖音 App 有接口，网页版无对应入口。
// 需要登录 Cookie；最近 7 天在 active_data.data，更早的按月份在 month_list。
const DOUYIN_MOBILE_STORY_API: &str = "https://aweme.snssdk.com/aweme/v1/story/profile/list/";
/// 网页端作者主页接口：移动端用户资料接口（`user/profile/other`）自 2026-12 起
/// 对部分账号返回 HTTP 200 空 body，无法再稳定取到数字 uid；网页端接口作为兜底。
const DOUYIN_WEB_USER_PROFILE_API: &str = "https://www.douyin.com/aweme/v1/web/user/profile/other/";
/// 移动端接口使用 App UA + 伪造设备参数即可匿名访问公开收藏夹。
const DOUYIN_MOBILE_USER_AGENT: &str = "Dalvik/2.1.0 (Linux; U; Android 9; NX789J Build/PQ3A.190605.05141530)";
const DOUYIN_COLLECTION_VIDEOS_API: &str = "https://www.douyin.com/aweme/v1/web/collects/video/list/";
const DOUYIN_WATCH_LATER_API: &str = "https://www.douyin.com/aweme/v1/web/watchlater/list/";
const DOUYIN_THEATER_FEED_API: &str = "https://www.douyin.com/aweme/v1/web/lvideo/theater/feed/";
const DOUYIN_THEATER_ITEMS_API: &str = "https://www.douyin.com/aweme/v1/web/lvideo/ent/aweme_list/";
const DOUYIN_SERIES_FEED_API: &str = "https://www.douyin.com/aweme/v1/web/series/card/feed/";
const DOUYIN_SERIES_ITEMS_API: &str = "https://www.douyin.com/aweme/v1/web/series/aweme/";
// 合集（mix）三件套：UP 的合集列表 → 合集详情 → 合集作品列表。
// 网页端缓存（secsdk 的 web_secsdk_runtime_cache）里也能看到 `mix/list`，
// 说明这正是作者主页「合集」标签实际调用的接口。
const DOUYIN_MIX_LIST_API: &str = "https://www.douyin.com/aweme/v1/web/mix/list/";
const DOUYIN_MIX_COLLECTION_API: &str = "https://www.douyin.com/aweme/v1/web/mix/listcollection/";
const DOUYIN_MIX_DETAIL_API: &str = "https://www.douyin.com/aweme/v1/web/mix/detail/";
const DOUYIN_MIX_AWEME_API: &str = "https://www.douyin.com/aweme/v1/web/mix/aweme/";
/// 合集作品接口每页固定 15 条（传 count=50 也只返回 15），用于估算翻页次数。
const DOUYIN_MIX_PAGE_SIZE: i64 = 15;
const DOUYIN_PUBLIC_SEARCH_API: &str = "https://www.sogou.com/web";
const DOUYIN_MSTOKEN_API: &str = "https://mssdk.bytedance.com/web/r/token?ms_appid=6383&msToken=T4bNG9W2rKF7hBNwaYssDErnJEobDAk641DFaOn4hcsfAM8slpbZeKPM4Ml4rhDQq18iY8nQ0JR3J87SLZtDiDqtZdZawfBjCWAgtolQsoEtG6MLETvo4fwr7F28zGJUFDdJgKEZHibNR0QshVBv28ygsQsJDzerKAtsgj9Pn5WsxyS1vfkiX3I%3D";
const DOUYIN_MSTOKEN_STR_DATA: &str = include_str!("douyin_mstoken_strdata.txt");
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
/// 抖音长列表每隔多少页输出一次进度，避免只在开始/结束时各打一条日志。
const DOUYIN_SCAN_PROGRESS_LOG_EVERY: usize = 10;

fn log_douyin_scan_progress(kind: &str, source_id: &str, page: usize, loaded: usize, has_more: bool) {
    if page == 1 || page.is_multiple_of(DOUYIN_SCAN_PROGRESS_LOG_EVERY) || !has_more {
        info!(
            "抖音{}扫描进度: source_id={}, 第 {} 页, 已获取 {} 条, 还有更多={}",
            kind, source_id, page, loaded, has_more
        );
    }
}

/// 抖音 Web 翻页请求之间的人工延迟，避免短时间连续请求触发频率风控（HTTP 403）。
/// 默认取全局风控配置的 base_request_delay（毫秒），最小不低于 800ms；
/// 自动退避开启且处于风控保持窗口内时，放大到 auto_backoff_base_seconds × 连续次数。
async fn douyin_page_delay() -> Duration {
    let config = crate::config::reload_config().submission_risk_control;
    let base = Duration::from_millis(config.base_request_delay.max(800));
    if !config.enable_auto_backoff {
        return base;
    }
    let state = douyin_risk_state().read().await;
    let Some(last_risk_at) = state.last_risk_at else {
        return base;
    };
    if last_risk_at.elapsed() >= RISK_BACKOFF_WINDOW {
        return base;
    }
    let max_multiplier = config.auto_backoff_max_multiplier.max(1);
    let multiplier = state.risk_streak.clamp(1, max_multiplier);
    let backoff = Duration::from_secs(config.auto_backoff_base_seconds.max(1).saturating_mul(multiplier));
    base.max(backoff)
}

/// 风控事件后的退避保持窗口：窗口内所有抖音 Web API 请求间隔都会被放大。
const RISK_BACKOFF_WINDOW: Duration = Duration::from_secs(120);
/// 抖音弹幕 32 秒窗口请求之间的短间隔（毫秒），平时避免背靠背突发请求。
const DOUYIN_DANMAKU_DELAY_MS: u64 = 150;

struct DouyinRiskState {
    /// 最近一次风控/限流事件发生时刻。
    last_risk_at: Option<Instant>,
    /// 风控事件连续计数（窗口内累加，用于阶梯放大退避）。
    risk_streak: u64,
}

fn douyin_risk_state() -> &'static RwLock<DouyinRiskState> {
    static STATE: OnceLock<RwLock<DouyinRiskState>> = OnceLock::new();
    STATE.get_or_init(|| {
        RwLock::new(DouyinRiskState {
            last_risk_at: None,
            risk_streak: 0,
        })
    })
}

/// 记录一次风控/限流事件；窗口内的连续事件会阶梯放大后续请求间隔。
async fn record_douyin_risk_event() {
    let mut state = douyin_risk_state().write().await;
    let now = Instant::now();
    state.risk_streak = match state.last_risk_at {
        Some(previous) if now.duration_since(previous) < RISK_BACKOFF_WINDOW => state.risk_streak.saturating_add(1),
        _ => 1,
    };
    state.last_risk_at = Some(now);
}

/// 风控退避是否生效（自动退避开关开启且仍在保持窗口内）。
async fn douyin_risk_backoff_active() -> bool {
    let config = crate::config::reload_config().submission_risk_control;
    if !config.enable_auto_backoff {
        return false;
    }
    douyin_risk_state()
        .read()
        .await
        .last_risk_at
        .is_some_and(|at| at.elapsed() < RISK_BACKOFF_WINDOW)
}

/// 抖音弹幕 32 秒窗口请求之间的间隔：平时短间隔降突发，风控退避期间跟随翻页退避。
async fn douyin_danmaku_delay() -> Duration {
    if douyin_risk_backoff_active().await {
        douyin_page_delay().await
    } else {
        Duration::from_millis(DOUYIN_DANMAKU_DELAY_MS)
    }
}

/// 抖音源扫描失败时，判断是否属于风控/限流类错误（用于退避后重试一次）。
pub(crate) fn is_douyin_risk_error(error: &anyhow::Error) -> bool {
    let message = error.to_string();
    message.contains("403")
        || message.contains("429")
        || message.contains("Forbidden")
        || message.contains("触发风控")
        || message.contains("限流")
        || message.contains("HTTP 50")
}

/// 抖音源因风控/限流失败后的退避重试间隔：复用全局风控退避间隔。
pub(crate) async fn douyin_risk_retry_delay() -> Duration {
    douyin_page_delay().await
}
/// signed_get 对风控/限流状态码的重试次数（403/429/5xx）。
const RISK_RETRY_ATTEMPTS: usize = 3;
const CATALOG_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

struct CatalogCacheEntry {
    fetched_at: Instant,
    items: Vec<YouTubeSearchResult>,
}

fn theater_catalog_cache() -> &'static RwLock<Option<CatalogCacheEntry>> {
    static CACHE: OnceLock<RwLock<Option<CatalogCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

fn series_catalog_cache() -> &'static RwLock<Option<CatalogCacheEntry>> {
    static CACHE: OnceLock<RwLock<Option<CatalogCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

#[derive(Clone)]
struct DouyinItemsCacheEntry {
    fetched_at: Instant,
    items: Vec<serde_json::Value>,
}

fn series_items_cache() -> &'static RwLock<HashMap<String, DouyinItemsCacheEntry>> {
    static CACHE: OnceLock<RwLock<HashMap<String, DouyinItemsCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn theater_items_cache() -> &'static RwLock<HashMap<String, DouyinItemsCacheEntry>> {
    static CACHE: OnceLock<RwLock<HashMap<String, DouyinItemsCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 合集作品缓存的单条记录：`aweme` 是原始作品，`episode` 是平台给出的集号。
///
/// 集号既可能出现在作品的 `mix_info.statis.current_episode`，也可能只在
/// 页级 `item_id_to_episode` 映射里，因此抓取时就把两者合并固化下来，
/// 避免缓存后丢失集号来源。
#[derive(Clone)]
struct DouyinMixItem {
    aweme: serde_json::Value,
    episode: Option<i32>,
}

#[derive(Clone)]
struct DouyinMixItemsCacheEntry {
    fetched_at: Instant,
    /// 是否已枚举到合集末尾（false 表示因 limit 提前停止）。
    complete: bool,
    items: Vec<DouyinMixItem>,
}

fn mix_items_cache() -> &'static RwLock<HashMap<String, DouyinMixItemsCacheEntry>> {
    static CACHE: OnceLock<RwLock<HashMap<String, DouyinMixItemsCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 短时缓存写入前清理过期条目，避免内存无限增长。
async fn store_fresh_items_cache(
    cache: &RwLock<HashMap<String, DouyinItemsCacheEntry>>,
    key: String,
    items: Vec<serde_json::Value>,
) {
    let mut guard = cache.write().await;
    guard.retain(|_, entry| entry.fetched_at.elapsed() < CATALOG_CACHE_TTL);
    guard.insert(
        key,
        DouyinItemsCacheEntry {
            fetched_at: Instant::now(),
            items,
        },
    );
}

/// 合集作品缓存的写入（与 [`store_fresh_items_cache`] 同样的过期清理策略）。
async fn store_fresh_mix_items_cache(key: String, complete: bool, items: Vec<DouyinMixItem>) {
    let mut guard = mix_items_cache().write().await;
    guard.retain(|_, entry| entry.fetched_at.elapsed() < CATALOG_CACHE_TTL);
    guard.insert(
        key,
        DouyinMixItemsCacheEntry {
            fetched_at: Instant::now(),
            complete,
            items,
        },
    );
}

#[derive(Debug, Deserialize)]
pub struct DouyinCookieImportRequest {
    pub cookies: String,
    #[serde(default)]
    pub webid: Option<String>,
    #[serde(default)]
    pub verify_fp: Option<String>,
    #[serde(default)]
    pub ms_token: Option<String>,
    /// 浏览器扩展同步的抖音 localStorage（secsdk 会话密钥，我的喜欢/收藏夹签名需要）。
    #[serde(default)]
    pub local_storage: Option<serde_json::Map<String, serde_json::Value>>,
    /// 导出页面的浏览器 UA（secsdk 签名环境使用）。
    #[serde(default)]
    pub ua: Option<String>,
    /// 导出页面地址（secsdk 签名环境使用）。
    #[serde(default)]
    pub href: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DouyinStatusResponse {
    pub logged_in: bool,
    pub cookie_path: String,
}

#[derive(Debug, Deserialize)]
pub struct DouyinSearchRequest {
    pub keyword: String,
}

#[derive(Debug, Deserialize)]
pub struct DouyinSourceVideosRequest {
    pub url: String,
    #[serde(default = "default_douyin_source_type")]
    pub source_type: String,
    pub page: Option<i32>,
    pub page_size: Option<i32>,
    pub keyword: Option<String>,
}

fn default_douyin_source_type() -> String {
    "douyin".to_string()
}

#[derive(Debug, Deserialize)]
pub struct DouyinCatalogRequest {
    pub source_type: String,
    pub keyword: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DouyinPost {
    pub id: String,
    pub url: String,
    pub title: String,
    pub uploader: String,
    /// 作者数字 uid；从作品项的 `author.uid` 解析，用于免请求移动端用户资料接口
    /// 直接拉取「日常」列表（该接口 2026-12 起对部分账号返回空 body）。
    pub author_uid: Option<String>,
    pub thumbnail: Option<String>,
    pub published_at: Option<String>,
    pub timestamp: Option<i64>,
    pub duration_seconds: Option<i32>,
    /// 剧集类来源（短剧/放映厅/合集）中的集号；普通作品为 None。
    pub episode_number: Option<i32>,
    pub digg_count: i64,
    pub is_image_post: bool,
    /// 是否为抖音「日常」（story）作品（仅在 App 接口出现，作者源扫描时合并）。
    pub is_story: bool,
}

#[derive(Debug, Clone)]
pub struct DouyinProfile {
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub(crate) struct DouyinDanmaku {
    pub danmaku_id: String,
    pub user_id: String,
    pub offset_time: i32,
    pub text: String,
    #[serde(default)]
    pub digg_count: i64,
}

struct PostPage {
    posts: Vec<DouyinPost>,
    has_more: bool,
    cursor: i64,
}

pub async fn douyin_status() -> Result<ApiResponse<DouyinStatusResponse>, ApiError> {
    let cookie_file = douyin_cookie_file();
    Ok(ApiResponse::ok(DouyinStatusResponse {
        logged_in: douyin_has_session(),
        cookie_path: cookie_file.map(|path| path.display().to_string()).unwrap_or_default(),
    }))
}

pub async fn import_douyin_cookie_file(
    Json(request): Json<DouyinCookieImportRequest>,
) -> Result<ApiResponse<YouTubeLoginResponse>, ApiError> {
    if !is_netscape_douyin_cookie_file(&request.cookies) {
        return Err(ApiError::bad_request(
            "文件不是包含 douyin.com 会话的 Netscape cookies.txt；请在电脑浏览器打开抖音后导出 cookies.txt",
        ));
    }
    validate_cookie_contents(&request.cookies).await?;
    // 游客 Cookie（只有 ttwid / UIFID / fpk 之类设备与风控字段）也能通过格式校验和
    // 首页可达性校验，但作者作品、收藏夹、我的喜欢等接口全部要求登录会话，导入后
    // 只会得到「导入成功但扫描全是警告」。这里在写入前就拦下，避免覆盖原有可用凭证。
    if douyin_login_cookie_name(&request.cookies).is_none() {
        return Err(ApiError::bad_request(
            "这份 Cookie 里没有抖音登录会话（缺 sessionid / sid_tt / uid_tt 等），说明导出时浏览器并未登录抖音。请用已登录抖音的普通浏览器窗口重新传输；无痕窗口或未登录的浏览器配置都不行",
        ));
    }
    // 自检失败要回滚，先快照导入前的旧凭证。
    let snapshot = DouyinCredentialSnapshot::capture();
    // 先清理旧会话（数据库 + 历史文件），再将新会话写入数据库。
    clear_douyin_login_state().await;
    set_douyin_cookies(&request.cookies).await?;
    let mut imported_device_fields = 0usize;
    if let Some(webid) = request
        .webid
        .as_deref()
        .map(str::trim)
        .filter(|value| valid_webid(value))
    {
        set_douyin_single_value(crate::credential_store::keys::DOUYIN_WEBID, webid).await?;
        imported_device_fields += 1;
    }
    if let Some(verify_fp) = request
        .verify_fp
        .as_deref()
        .map(str::trim)
        .filter(|value| valid_verify_fp(value))
    {
        set_douyin_single_value(crate::credential_store::keys::DOUYIN_VERIFY_FP, verify_fp).await?;
        imported_device_fields += 1;
    }
    if let Some(ms_token) = request
        .ms_token
        .as_deref()
        .map(str::trim)
        .filter(|value| valid_ms_token(value))
    {
        set_douyin_single_value(crate::credential_store::keys::DOUYIN_MSTOKEN, ms_token).await?;
        imported_device_fields += 1;
    }
    // 登录助手同步的 localStorage 里包含抖音 secsdk 会话密钥（security-sdk/SLARDAR 等），
    // 「我的喜欢」「收藏夹」接口签名需要用到；写入数据库供签名器读取。
    let mut secsdk_imported = false;
    if let Some(local_storage) = request.local_storage.as_ref().filter(|map| !map.is_empty()) {
        let secsdk = serde_json::json!({
            "localStorage": local_storage,
            "ua": request.ua.clone().unwrap_or_default(),
            "href": request.href.clone().unwrap_or_default(),
            "ssr_user_id": "",
        });
        set_douyin_secsdk(&serde_json::to_string(&secsdk).context("序列化抖音 secsdk 会话失败")?).await?;
        secsdk_imported = true;
        info!(
            target: "bili_sync_rs::douyin",
            keys = local_storage.len(),
            "已同步抖音 secsdk 签名会话（{} 个密钥）",
            local_storage.len()
        );
    } else {
        warn!(
            target: "bili_sync_rs::douyin",
            "导入抖音 cookies 未携带 secsdk 签名会话（local_storage 为空）：请用电脑端登录助手完整传输，勿只导入 cookies.txt"
        );
    }
    // 端到端自检：字段齐全不代表会话有效（可能已被平台注销），再请求一次当前登录
    // 用户资料确认。明确「用户未登录」时回滚，避免把可用会话换成坏会话。
    let verified_suffix = match verify_douyin_import().await {
        DouyinImportVerification::LoggedIn { uid, nickname } => {
            info!(
                target: "bili_sync_rs::douyin",
                %uid,
                %nickname,
                "抖音登录凭证自检通过（账号：{nickname}）"
            );
            format!("；登录态已校验（账号：{nickname}）")
        }
        DouyinImportVerification::NotLoggedIn(detail) => {
            snapshot.restore().await;
            return Err(ApiError::bad_request(format!(
                "导入的抖音凭证不是登录状态（{detail}），原有凭证未被覆盖。请在已登录抖音的普通浏览器窗口里重新传输登录状态"
            )));
        }
        DouyinImportVerification::Unconfirmed(detail) => {
            warn!(
                target: "bili_sync_rs::douyin",
                "抖音登录凭证自检未能确认（{detail}），已按导入成功处理；若扫描持续失败请检查外源网络或稍后重新导入"
            );
            "；⚠ 登录态自检未通过（可能被风控或网络拦截），若扫描仍失败请稍后重新导入".to_string()
        }
    };
    let device_suffix = if imported_device_fields > 0 {
        format!("及 {imported_device_fields} 项浏览器设备参数")
    } else {
        String::new()
    };
    let secsdk_suffix = if secsdk_imported {
        "；我的喜欢/收藏夹签名会话已同步 ✓".to_string()
    } else {
        "；⚠ 未同步抖音 secsdk 签名会话（我的喜欢/收藏夹不可用；作者作品扫描也可能被平台风控拒绝，建议用电脑端登录助手完整传输一次登录状态）".to_string()
    };
    Ok(ApiResponse::ok(YouTubeLoginResponse {
        logged_in: true,
        message: format!(
            "已导入抖音登录凭证{device_suffix}{verified_suffix}；作者作品扫描和媒体解析将使用此状态{secsdk_suffix}"
        ),
    }))
}

pub async fn search_douyin(
    Query(request): Query<DouyinSearchRequest>,
) -> Result<ApiResponse<YouTubeSearchResponse>, ApiError> {
    ensure_session()?;
    let keyword = request.keyword.trim();
    if keyword.is_empty() {
        return Err(ApiError::bad_request("请输入抖音作者关键词"));
    }
    let mut response = fetch_douyin_user_search(keyword, false).await?;
    if douyin_search_was_blocked(&response) && !imported_cookie_has_ms_token() {
        // mssdk token 有时会提前失效。仅对程序补出的 token 刷新并重试一次；
        // 浏览器导出的 msToken 则始终以用户真实会话为准。
        response = fetch_douyin_user_search(keyword, true).await?;
    }
    let search_was_blocked = douyin_search_was_blocked(&response);
    let mut results = Vec::new();
    let mut users = Vec::new();
    collect_user_infos(&response, &mut users);
    let mut seen = HashSet::new();
    for user in users {
        if let Some(result) = user_to_search_result(user) {
            let Some(sec_uid) = result.channel_id.as_ref() else {
                continue;
            };
            if seen.insert(sec_uid.clone()) {
                results.push(result);
            }
        }
    }

    // 抖音的用户搜索接口经常对服务端 Cookie 重放返回 verify_check / hit_shark，
    // 即使同一 Cookie 的作者作品、本人资料和关注列表都正常。这里仅把公共搜索
    // 当作 sec_uid 发现入口，再逐个调用抖音官方 profile/other 接口校验和补全资料，
    // 避免把搜索引擎摘要当成最终作者数据。
    if results.is_empty() {
        match search_public_douyin_profiles(keyword).await {
            Ok(fallback) => results = fallback,
            Err(error) if search_was_blocked => {
                return Err(anyhow!("抖音搜索触发安全验证，备用作者检索也失败：{error}").into());
            }
            Err(error) => warn!(error = %error, keyword, "抖音备用作者搜索失败"),
        }
    }
    if results.is_empty() && search_was_blocked {
        return Err(anyhow!("抖音搜索触发安全验证，且没有找到可由抖音官方资料接口确认的作者").into());
    }
    let total = results.len();
    Ok(ApiResponse::ok(YouTubeSearchResponse {
        success: true,
        results,
        total,
    }))
}

async fn fetch_douyin_user_search(keyword: &str, force_ms_token_refresh: bool) -> Result<serde_json::Value> {
    ensure_search_ms_token(force_ms_token_refresh).await?;
    let cookies = cookie_values();
    let uifid = cookies
        .get("UIFID")
        .or_else(|| cookies.get("UIFID_TEMP"))
        .cloned()
        .context("抖音 Cookie 缺少 UIFID，请重新导出并导入完整 cookies.txt")?;
    let verify_fp = stable_verify_fp().await?;
    // 这里严格使用浏览器 HAR 中 type=user 首屏请求的参数、顺序和网页版本。
    // 搜索接口比作品/资料接口校验更严格，不能复用后者的 29.1.0 参数集合。
    let mut pairs = vec![
        ("device_platform", "webapp".to_string()),
        ("aid", "6383".to_string()),
        ("channel", "channel_pc_web".to_string()),
        ("search_channel", "aweme_user_web".to_string()),
        ("keyword", keyword.to_string()),
        ("search_source", "normal_search".to_string()),
        ("query_correct_type", "1".to_string()),
        ("is_filter_search", "0".to_string()),
        ("from_group_id", String::new()),
        ("disable_rs", "0".to_string()),
        ("offset", "0".to_string()),
        ("count", "10".to_string()),
        ("need_filter_settings", "1".to_string()),
        ("list_type", "single".to_string()),
        ("pc_search_top_1_params", r#"{"enable_ai_search_top_1":1}"#.to_string()),
        ("update_version_code", "170400".to_string()),
        ("pc_client_type", "1".to_string()),
        ("pc_libra_divert", "Windows".to_string()),
        ("support_h265", "1".to_string()),
        ("support_dash", "1".to_string()),
        ("cpu_core_num", "16".to_string()),
        ("version_code", "170400".to_string()),
        ("version_name", "17.4.0".to_string()),
        ("cookie_enabled", "true".to_string()),
        ("screen_width", "2560".to_string()),
        ("screen_height", "1440".to_string()),
        ("browser_language", "zh-CN".to_string()),
        ("browser_platform", "Win32".to_string()),
        ("browser_name", "Chrome".to_string()),
        ("browser_version", "149.0.0.0".to_string()),
        ("browser_online", "true".to_string()),
        ("engine_name", "Blink".to_string()),
        ("engine_version", "149.0.0.0".to_string()),
        ("os_name", "Windows".to_string()),
        ("os_version", "10".to_string()),
        ("device_memory", "32".to_string()),
        ("platform", "PC".to_string()),
        ("downlink", "10".to_string()),
        ("effective_type", "4g".to_string()),
        ("round_trip_time", "0".to_string()),
        ("webid", stable_webid().await?),
        ("uifid", uifid.clone()),
        ("verifyFp", verify_fp.clone()),
        ("fp", verify_fp),
    ];
    if let Some(ms_token) = cookies.get("msToken").cloned() {
        pairs.push(("msToken", ms_token));
    }

    let mut referer = reqwest::Url::parse("https://www.douyin.com/jingxuan/search/")?;
    referer
        .path_segments_mut()
        .map_err(|_| anyhow!("无法构造抖音搜索来源页面"))?
        .pop_if_empty()
        .push(keyword);
    referer
        .query_pairs_mut()
        .append_pair("aid", &Uuid::new_v4().to_string())
        .append_pair("type", "user");
    // 当前搜索接口在具有真实 msToken、webid、verifyFp 和浏览器 TLS 指纹时，
    // 首屏请求不要求 a_bogus。反而附加旧版签名会直接触发 verify_check。
    // 作品、资料等既有接口仍继续走项目原来的 signed_get，互不影响。
    browser_get_with_referer(DOUYIN_USER_SEARCH_API, pairs, referer.as_str()).await
}

async fn fetch_douyin_general_search(keyword: &str) -> Result<serde_json::Value> {
    ensure_search_ms_token(false).await?;
    let cookies = cookie_values();
    let uifid = cookies
        .get("UIFID")
        .or_else(|| cookies.get("UIFID_TEMP"))
        .cloned()
        .context("抖音 Cookie 缺少 UIFID，请重新导出并导入完整 cookies.txt")?;
    let verify_fp = stable_verify_fp().await?;
    let mut pairs = vec![
        ("device_platform", "webapp".to_string()),
        ("aid", "6383".to_string()),
        ("channel", "channel_pc_web".to_string()),
        ("search_channel", "aweme_general".to_string()),
        ("keyword", keyword.to_string()),
        ("search_source", "normal_search".to_string()),
        ("query_correct_type", "1".to_string()),
        ("is_filter_search", "0".to_string()),
        ("from_group_id", String::new()),
        ("disable_rs", "0".to_string()),
        ("offset", "0".to_string()),
        ("count", "20".to_string()),
        ("need_filter_settings", "1".to_string()),
        ("list_type", "single".to_string()),
        ("pc_search_top_1_params", r#"{"enable_ai_search_top_1":1}"#.to_string()),
        ("update_version_code", "170400".to_string()),
        ("pc_client_type", "1".to_string()),
        ("pc_libra_divert", "Windows".to_string()),
        ("support_h265", "1".to_string()),
        ("support_dash", "1".to_string()),
        ("cpu_core_num", "16".to_string()),
        ("version_code", "170400".to_string()),
        ("version_name", "17.4.0".to_string()),
        ("cookie_enabled", "true".to_string()),
        ("screen_width", "2560".to_string()),
        ("screen_height", "1440".to_string()),
        ("browser_language", "zh-CN".to_string()),
        ("browser_platform", "Win32".to_string()),
        ("browser_name", "Chrome".to_string()),
        ("browser_version", "149.0.0.0".to_string()),
        ("browser_online", "true".to_string()),
        ("engine_name", "Blink".to_string()),
        ("engine_version", "149.0.0.0".to_string()),
        ("os_name", "Windows".to_string()),
        ("os_version", "10".to_string()),
        ("device_memory", "32".to_string()),
        ("platform", "PC".to_string()),
        ("downlink", "10".to_string()),
        ("effective_type", "4g".to_string()),
        ("round_trip_time", "0".to_string()),
        ("webid", stable_webid().await?),
        ("uifid", uifid),
        ("verifyFp", verify_fp.clone()),
        ("fp", verify_fp),
    ];
    if let Some(ms_token) = cookies.get("msToken").cloned() {
        pairs.push(("msToken", ms_token));
    }

    let mut referer = reqwest::Url::parse("https://www.douyin.com/search/")?;
    referer
        .path_segments_mut()
        .map_err(|_| anyhow!("无法构造抖音综合搜索来源页面"))?
        .pop_if_empty()
        .push(keyword);
    referer.query_pairs_mut().append_pair("type", "general");
    browser_get_with_referer(DOUYIN_GENERAL_SEARCH_API, pairs, referer.as_str()).await
}

pub async fn get_douyin_followings() -> Result<ApiResponse<YouTubeSearchResponse>, ApiError> {
    ensure_session()?;
    let self_response = signed_get(DOUYIN_PROFILE_SELF_API, common_query_pairs()).await?;
    ensure_douyin_status_ok(&self_response, "获取当前抖音账号")?;
    let user = self_response
        .get("user")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| anyhow!("抖音返回成功但缺少当前账号资料，请重新导入 Cookie"))?;
    let user = serde_json::Value::Object(user.clone());
    let uid = text(&user, &["uid"]).ok_or_else(|| anyhow!("当前抖音账号资料缺少 uid"))?;
    let sec_uid = text(&user, &["sec_uid", "sec_user_id"]).ok_or_else(|| anyhow!("当前抖音账号资料缺少 sec_uid"))?;

    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut offset = 0i64;
    let mut min_time = 0i64;
    let mut max_time = 0i64;
    for page in 0..250 {
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("user_id", uid.clone()),
            ("sec_user_id", sec_uid.clone()),
            ("offset", offset.to_string()),
            ("min_time", min_time.to_string()),
            ("max_time", max_time.to_string()),
            ("count", "20".to_string()),
            ("source_type", "4".to_string()),
            ("gps_access", "0".to_string()),
            ("address_book_access", "0".to_string()),
            ("is_top", "1".to_string()),
        ]);
        let response = signed_get(DOUYIN_FOLLOWING_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取已关注抖音作者")?;
        let followings = ["followings", "follow_list", "user_list"]
            .iter()
            .find_map(|key| response.get(*key).and_then(serde_json::Value::as_array));
        let Some(followings) = followings else {
            if page == 0 {
                return Err(anyhow!("抖音关注列表响应缺少作者数据，请重新导入 Cookie").into());
            }
            break;
        };
        for following in followings {
            if let Some(result) = user_to_search_result(following) {
                let Some(following_sec_uid) = result.channel_id.as_ref() else {
                    continue;
                };
                if seen.insert(following_sec_uid.clone()) {
                    results.push(result);
                }
            }
        }

        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        if !has_more {
            break;
        }
        let next_offset = response.get("offset").and_then(value_as_i64).unwrap_or(offset);
        let next_min_time = response.get("min_time").and_then(value_as_i64).unwrap_or(min_time);
        let next_max_time = response.get("max_time").and_then(value_as_i64).unwrap_or(max_time);
        if next_offset == offset && next_min_time == min_time && next_max_time == max_time {
            warn!(page, "抖音关注列表游标没有前进，停止继续分页");
            break;
        }
        offset = next_offset;
        min_time = next_min_time;
        max_time = next_max_time;
    }
    let total = results.len();
    Ok(ApiResponse::ok(YouTubeSearchResponse {
        success: true,
        results,
        total,
    }))
}

/// 返回需要在添加源页面右侧选择的抖音列表，交互方式与 B 站收藏夹/合集一致。
pub async fn get_douyin_catalog(
    Query(request): Query<DouyinCatalogRequest>,
) -> Result<ApiResponse<YouTubeSearchResponse>, ApiError> {
    ensure_session()?;
    let source_type = request.source_type.trim().to_ascii_lowercase();
    let keyword = request
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let direct_id = keyword.filter(|value| value.chars().all(|character| character.is_ascii_digit()));
    let used_keyword_search = keyword.is_some() && direct_id.is_none();
    let mut results: Vec<YouTubeSearchResult> = match (source_type.as_str(), direct_id) {
        ("douyin_theater", Some(id)) => fetch_theater_catalog_item(id).await?.into_iter().collect(),
        ("douyin_series", Some(id)) => fetch_series_catalog_item(id).await?.into_iter().collect(),
        ("douyin_mix", Some(id)) => fetch_mix_catalog_item(id).await?.into_iter().collect(),
        ("douyin_collection", _) => match keyword {
            Some(keyword) => fetch_user_collection_catalog(keyword).await?,
            None => fetch_collection_catalog().await?,
        },
        ("douyin_theater", _) if keyword.is_some() => fetch_catalog_from_general_search(keyword.unwrap(), true).await?,
        ("douyin_series", _) if keyword.is_some() => fetch_catalog_from_general_search(keyword.unwrap(), false).await?,
        ("douyin_mix", _) if keyword.is_some() => fetch_user_mix_catalog(keyword.unwrap()).await?,
        ("douyin_theater", _) => fetch_theater_catalog().await?,
        ("douyin_series", _) => fetch_series_catalog().await?,
        // 无关键词时读取当前账号「收藏的合集」，对应 B 站「关注的合集」入口；
        // 输入作者后仍可改查该作者创建的合集。
        ("douyin_mix", _) => fetch_favorite_mix_catalog().await?,
        _ => return Err(ApiError::bad_request("右侧列表仅支持合集、收藏夹、放映厅或短剧")),
    };
    // 综合搜索接口已经按作品标题/演员/描述做相关性检索，系列名本身不一定
    // 包含关键词；再做本地 contains 会把真实命中的结果误删。
    if let Some(keyword) = keyword.filter(|_| !used_keyword_search && source_type.as_str() != "douyin_collection") {
        let keyword = keyword.to_lowercase();
        results.retain(|item| {
            item.title.to_lowercase().contains(&keyword)
                || item.author.to_lowercase().contains(&keyword)
                || item.description.to_lowercase().contains(&keyword)
                || item
                    .channel_id
                    .as_deref()
                    .is_some_and(|id| id.to_lowercase().contains(&keyword))
                || item.youtube_url.to_lowercase().contains(&keyword)
        });
    }
    let total = results.len();
    Ok(ApiResponse::ok(YouTubeSearchResponse {
        success: true,
        results,
        total,
    }))
}

/// 使用抖音网页端综合搜索直接找放映厅/短剧系列。
///
/// 旧实现需要串行翻最多 30 页首页 feed，再在本地过滤，单次搜索需要十几到
/// 二十多秒。该接口直接由抖音服务端检索，一次请求即可返回相关系列。
async fn fetch_catalog_from_general_search(keyword: &str, theater: bool) -> Result<Vec<YouTubeSearchResult>> {
    let response = fetch_douyin_general_search(keyword).await?;
    ensure_douyin_status_ok(
        &response,
        if theater {
            "搜索抖音放映厅"
        } else {
            "搜索抖音短剧"
        },
    )?;

    let mut results = Vec::new();
    let mut seen = HashSet::new();
    if theater {
        collect_theater_search_results(&response, &mut results, &mut seen);
    } else {
        collect_series_search_results(&response, &mut results, &mut seen);
    }
    if results.is_empty() {
        // 放映厅作品在综合搜索中经常不携带 lvideo_brief；短剧也可能因
        // 关键词只命中剧集标题而缺少 series_info。此时用放大页容量后的有限 feed
        // 回退，保留搜索覆盖率，但不再串行请求 30 页。
        let mut fallback = if theater {
            fetch_theater_catalog().await?
        } else {
            fetch_series_catalog().await?
        };
        let keyword_lower = keyword.to_lowercase();
        fallback.retain(|item| {
            item.title.to_lowercase().contains(&keyword_lower)
                || item.author.to_lowercase().contains(&keyword_lower)
                || item.description.to_lowercase().contains(&keyword_lower)
                || item
                    .channel_id
                    .as_deref()
                    .is_some_and(|id| id.to_lowercase().contains(&keyword_lower))
        });
        results = fallback;
    }
    debug!(
        keyword,
        source_type = if theater { "douyin_theater" } else { "douyin_series" },
        count = results.len(),
        "抖音综合搜索完成"
    );
    Ok(results)
}

fn collect_theater_search_results(
    value: &serde_json::Value,
    results: &mut Vec<YouTubeSearchResult>,
    seen: &mut HashSet<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(result) = theater_to_search_result(value) {
                let id = result.channel_id.clone().unwrap_or_default();
                if !id.is_empty() && seen.insert(id) {
                    results.push(result);
                }
            }
            for child in map.values() {
                collect_theater_search_results(child, results, seen);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_theater_search_results(item, results, seen);
            }
        }
        _ => {}
    }
}

fn collect_series_search_results(
    value: &serde_json::Value,
    results: &mut Vec<YouTubeSearchResult>,
    seen: &mut HashSet<String>,
) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(series) = map.get("series_info") {
                if let Some(result) = series_to_search_result(series) {
                    let id = result.channel_id.clone().unwrap_or_default();
                    if !id.is_empty() && seen.insert(id) {
                        results.push(result);
                    }
                }
            }
            // 部分搜索卡片直接以 `series` 包装，而非作品内的 `series_info`。
            if let Some(series) = map.get("series") {
                if let Some(result) = series_to_search_result(series) {
                    let id = result.channel_id.clone().unwrap_or_default();
                    if !id.is_empty() && seen.insert(id) {
                        results.push(result);
                    }
                }
            }
            for child in map.values() {
                collect_series_search_results(child, results, seen);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_series_search_results(item, results, seen);
            }
        }
        _ => {}
    }
}

fn theater_to_search_result(item: &serde_json::Value) -> Option<YouTubeSearchResult> {
    let album = item.pointer("/lvideo_brief/album_info")?;
    let id = text(album, &["album_id"])?;
    Some(YouTubeSearchResult {
        result_type: "douyin_theater".to_string(),
        title: text(album, &["title"]).unwrap_or_else(|| format!("放映厅 {id}")),
        author: text(item.get("author").unwrap_or(&serde_json::Value::Null), &["nickname"]).unwrap_or_default(),
        youtube_url: format!("https://www.douyin.com/lvdetail/{id}"),
        channel_id: Some(id),
        cover: image_url(album.get("cover")).unwrap_or_default(),
        description: text(album, &["category_str_topic", "region"]).unwrap_or_default(),
        follower: None,
    })
}

fn series_to_search_result(series: &serde_json::Value) -> Option<YouTubeSearchResult> {
    let id = text(series, &["series_id"])?;
    let stats = series.get("stats").unwrap_or(&serde_json::Value::Null);
    let episodes = integer(stats, &["total_episode", "updated_to_episode"]).unwrap_or_default();
    Some(YouTubeSearchResult {
        result_type: "douyin_series".to_string(),
        title: text(series, &["series_name"]).unwrap_or_else(|| format!("短剧 {id}")),
        author: series
            .get("author")
            .and_then(|author| text(author, &["nickname"]))
            .unwrap_or_default(),
        youtube_url: format!("https://www.douyin.com/series/{id}"),
        channel_id: Some(id),
        cover: image_url(series.get("cover_url")).unwrap_or_default(),
        description: text(series, &["desc"]).unwrap_or_else(|| format!("共 {episodes} 集")),
        follower: Some(episodes),
    })
}

async fn fetch_theater_catalog_item(id: &str) -> Result<Option<YouTubeSearchResult>> {
    let mut pairs = common_query_pairs();
    pairs.push(("album_ids", id.to_string()));
    let response = signed_get(DOUYIN_THEATER_ITEMS_API, pairs).await?;
    Ok(response
        .get("aweme_list")
        .and_then(serde_json::Value::as_array)
        .and_then(|items| items.iter().find_map(theater_to_search_result)))
}

async fn fetch_series_catalog_item(id: &str) -> Result<Option<YouTubeSearchResult>> {
    let mut pairs = common_query_pairs();
    pairs.extend([
        ("offset", "0".to_string()),
        ("count", "10".to_string()),
        ("content_type", "0".to_string()),
        ("insert_series_id_list", id.to_string()),
    ]);
    let response = signed_get(DOUYIN_SERIES_FEED_API, pairs).await?;
    ensure_douyin_status_ok(&response, "获取抖音短剧详情")?;
    Ok(response
        .get("card_list")
        .and_then(serde_json::Value::as_array)
        .and_then(|cards| {
            cards.iter().find_map(|card| {
                let series = card.get("series")?;
                (text(series, &["series_id"]).as_deref() == Some(id))
                    .then(|| series_to_search_result(series))
                    .flatten()
            })
        }))
}

async fn fetch_collection_catalog() -> Result<Vec<YouTubeSearchResult>> {
    let mut cursor = 0i64;
    let mut results = Vec::new();
    for _ in 0..100 {
        let mut pairs = common_query_pairs();
        pairs.extend([("cursor", cursor.to_string()), ("count", "12".to_string())]);
        let response = signed_get(DOUYIN_COLLECTIONS_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音收藏夹")?;
        for item in response
            .get("collects_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = text(item, &["collects_id_str", "collects_id"]) else {
                continue;
            };
            let title = text(item, &["collects_name"]).unwrap_or_else(|| format!("收藏夹 {id}"));
            let count = collection_video_count(item);
            results.push(YouTubeSearchResult {
                result_type: "douyin_collection".to_string(),
                title,
                author: item
                    .get("user_info")
                    .and_then(|user| text(user, &["nickname"]))
                    .unwrap_or_default(),
                youtube_url: format!("https://www.douyin.com/collection/{id}"),
                channel_id: Some(id),
                cover: image_url(item.get("collects_cover")).unwrap_or_default(),
                description: count.map(|n| format!("共 {n} 个作品")).unwrap_or_default(),
                follower: count,
            });
        }
        if !response.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = response.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(results)
}

/// 按 UP 搜索其公开收藏夹（移动端接口，无需登录）。
/// keyword 支持：作者主页链接、抖音号、昵称关键词。
async fn fetch_user_collection_catalog(keyword: &str) -> Result<Vec<YouTubeSearchResult>> {
    let trimmed = keyword.trim();
    let mut users: Vec<(String, String)> = Vec::new();
    if trimmed.contains('/') {
        let sec_uid = resolve_sec_user_id(trimmed).await?;
        users.push((sec_uid, String::new()));
    } else {
        let response = fetch_douyin_user_search(trimmed, false).await?;
        let mut raw_users = Vec::new();
        collect_user_infos(&response, &mut raw_users);
        for user in raw_users {
            if let Some(sec_uid) = text(user, &["sec_uid", "sec_user_id"]) {
                let nickname = text(user, &["nickname"]).unwrap_or_default();
                users.push((sec_uid, nickname));
            }
        }
        if users.is_empty() {
            bail!("未找到匹配的抖音作者：{trimmed}");
        }
    }
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for (sec_uid, fallback_nickname) in users {
        let mut items = fetch_user_collects_via_mobile(&sec_uid).await?;
        for item in &mut items {
            if item.author.is_empty() {
                item.author = fallback_nickname.clone();
            }
        }
        for item in items {
            if seen.insert(item.youtube_url.clone()) {
                results.push(item);
            }
        }
        if results.len() >= 60 {
            break;
        }
    }
    Ok(results)
}

/// 移动端 collects/list：传入 sec_owner_user_id 即可匿名读取该用户的公开收藏夹。
async fn fetch_user_collects_via_mobile(sec_uid: &str) -> Result<Vec<YouTubeSearchResult>> {
    let client = reqwest::Client::builder()
        .user_agent(DOUYIN_MOBILE_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?;
    let mut cursor = 0i64;
    let mut results = Vec::new();
    for _ in 0..10 {
        let mut pairs = mobile_device_params();
        pairs.extend([
            ("sec_owner_user_id", sec_uid.to_string()),
            ("count", "20".to_string()),
            ("cursor", cursor.to_string()),
        ]);
        let url = reqwest::Url::parse_with_params(DOUYIN_MOBILE_COLLECTS_API, &pairs)?;
        let response = client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .context("请求抖音移动端收藏夹接口失败")?;
        if !response.status().is_success() {
            bail!("抖音移动端收藏夹接口返回 HTTP {}", response.status());
        }
        let json: serde_json::Value = response.json().await.context("解析抖音移动端收藏夹响应失败")?;
        ensure_douyin_status_ok(&json, "获取抖音 UP 收藏夹")?;
        for item in json
            .get("collects_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = text(item, &["collects_id_str", "collects_id"]) else {
                continue;
            };
            let title = text(item, &["collects_name"]).unwrap_or_else(|| format!("收藏夹 {id}"));
            let count = collection_video_count(item);
            results.push(YouTubeSearchResult {
                result_type: "douyin_collection".to_string(),
                title,
                author: item
                    .get("user_info")
                    .and_then(|user| text(user, &["nickname"]))
                    .unwrap_or_default(),
                youtube_url: format!("https://www.douyin.com/collection/{id}"),
                channel_id: Some(id),
                cover: image_url(item.get("collects_cover")).unwrap_or_default(),
                description: count.map(|n| format!("共 {n} 个作品")).unwrap_or_default(),
                follower: count,
            });
        }
        if !json.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = json.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(results)
}

/// 抖音收藏夹接口偶发不返回 total_number，兜底尝试其他数字字段；
/// 全部缺失时返回 None，避免把作品数误显示为 0。
fn collection_video_count(item: &serde_json::Value) -> Option<i64> {
    for key in ["total_number", "aweme_count", "video_count", "collect_count"] {
        if let Some(value) = integer(item, &[key]) {
            if value > 0 {
                return Some(value);
            }
        }
    }
    None
}
/// 移动端收藏夹接口需要的设备参数：伪造一组稳定值即可匿名访问公开收藏夹。
fn mobile_device_params() -> Vec<(&'static str, String)> {
    vec![
        ("aid", "1128".to_string()),
        ("device_platform", "android".to_string()),
        ("version_code", "390300".to_string()),
        ("version_name", "39.3.0".to_string()),
        ("app_name", "aweme".to_string()),
        ("os", "android".to_string()),
        ("device_type", "NX789J".to_string()),
        ("language", "zh".to_string()),
        ("os_api", "28".to_string()),
        ("os_version", "9".to_string()),
        ("resolution", "1080*1920".to_string()),
        ("dpi", "420".to_string()),
        ("channel", "update".to_string()),
        ("iid", "1234567890123456".to_string()),
        ("device_id", "1234567890123456".to_string()),
    ]
}

async fn fetch_theater_catalog() -> Result<Vec<YouTubeSearchResult>> {
    if let Some(cached) = theater_catalog_cache().read().await.as_ref() {
        if cached.fetched_at.elapsed() < CATALOG_CACHE_TTL {
            return Ok(cached.items.clone());
        }
    }
    let items = fetch_theater_catalog_uncached().await?;
    *theater_catalog_cache().write().await = Some(CatalogCacheEntry {
        fetched_at: Instant::now(),
        items: items.clone(),
    });
    Ok(items)
}

async fn fetch_theater_catalog_uncached() -> Result<Vec<YouTubeSearchResult>> {
    let mut cursor = 0i64;
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..6 {
        let mut pairs = common_query_pairs();
        pairs.extend([
            // 网页端默认每页只拉 12 条，搜索时会导致大量串行请求。
            // 后端支持更大的 count，减少首次构建列表的翻页次数。
            ("count", "50".to_string()),
            ("custom_album_type", "0".to_string()),
            ("cursor", cursor.to_string()),
        ]);
        let response = signed_get(DOUYIN_THEATER_FEED_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音放映厅")?;
        for item in response
            .get("aweme_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(result) = theater_to_search_result(item) else {
                continue;
            };
            let id = result.channel_id.clone().unwrap_or_default();
            if !seen.insert(id) {
                continue;
            }
            results.push(result);
        }
        if !response.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = response.get("next_cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(results)
}

async fn fetch_series_catalog() -> Result<Vec<YouTubeSearchResult>> {
    if let Some(cached) = series_catalog_cache().read().await.as_ref() {
        if cached.fetched_at.elapsed() < CATALOG_CACHE_TTL {
            return Ok(cached.items.clone());
        }
    }
    let items = fetch_series_catalog_uncached().await?;
    *series_catalog_cache().write().await = Some(CatalogCacheEntry {
        fetched_at: Instant::now(),
        items: items.clone(),
    });
    Ok(items)
}

async fn fetch_series_catalog_uncached() -> Result<Vec<YouTubeSearchResult>> {
    let mut offset = 0i64;
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..6 {
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("offset", offset.to_string()),
            ("count", "50".to_string()),
            ("content_type", "0".to_string()),
            ("insert_series_id_list", String::new()),
        ]);
        let response = signed_get(DOUYIN_SERIES_FEED_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音短剧")?;
        for card in response
            .get("card_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(result) = card.get("series").and_then(series_to_search_result) else {
                continue;
            };
            let id = result.channel_id.clone().unwrap_or_default();
            if !seen.insert(id) {
                continue;
            }
            results.push(result);
        }
        if !response.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = response.get("offset").and_then(value_as_i64).unwrap_or(offset);
        if next == offset {
            break;
        }
        offset = next;
    }
    Ok(results)
}

fn user_to_search_result(user: &serde_json::Value) -> Option<YouTubeSearchResult> {
    let sec_uid = text(user, &["sec_uid", "sec_user_id"])?;
    let nickname = text(user, &["nickname", "unique_id"]).unwrap_or_else(|| sec_uid.clone());
    Some(YouTubeSearchResult {
        result_type: "douyin_user".to_string(),
        title: nickname,
        author: text(user, &["unique_id", "short_id"]).unwrap_or_default(),
        youtube_url: format!("https://www.douyin.com/user/{sec_uid}"),
        channel_id: Some(sec_uid),
        cover: image_url(user.get("avatar_larger").or_else(|| user.get("avatar_thumb"))).unwrap_or_default(),
        description: text(user, &["signature"]).unwrap_or_default(),
        follower: integer(user, &["follower_count", "mplatform_followers_count"]),
    })
}

fn douyin_search_was_blocked(response: &serde_json::Value) -> bool {
    response
        .get("search_nil_info")
        .and_then(|value| value.get("search_nil_type").or_else(|| value.get("search_nil_item")))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| matches!(value, "verify_check" | "antispam_check" | "hit_shark"))
}

async fn search_public_douyin_profiles(keyword: &str) -> Result<Vec<YouTubeSearchResult>> {
    let query = format!("{keyword} 抖音");
    let url = reqwest::Url::parse_with_params(DOUYIN_PUBLIC_SEARCH_API, &[("query", query)])?;
    let response = reqwest::Client::builder()
        .user_agent(douyin_sign::user_agent())
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?
        .get(url)
        .header(reqwest::header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
        .send()
        .await
        .context("请求抖音作者备用搜索失败")?;
    if !response.status().is_success() {
        bail!("抖音作者备用搜索返回 HTTP {}", response.status());
    }
    let body = response.text().await?;
    // 搜索引擎不一定直接收录作者主页，通常更容易命中该作者发布的视频或图文。
    // 两类链接都收集：主页通过 profile/other 校验，作品通过 aweme/detail 反查
    // author。这样官方搜索接口临时触发 verify_check 时仍能得到经过抖音官方
    // 接口确认的作者，而不是把搜索引擎摘要直接返回给前端。
    let user_regex = Regex::new(r#"https?://www\.douyin\.com/user/(MS4w[A-Za-z0-9_-]+)"#)?;
    let aweme_regex = Regex::new(r#"https?://www\.douyin\.com/(?:video|note)/(\d+)"#)?;
    let mut sec_uids = Vec::new();
    let mut aweme_ids = Vec::new();
    let mut seen_candidates = HashSet::new();
    let mut seen_aweme_ids = HashSet::new();
    for captures in user_regex.captures_iter(&body) {
        let Some(sec_uid) = captures.get(1).map(|value| value.as_str().to_string()) else {
            continue;
        };
        if seen_candidates.insert(sec_uid.clone()) {
            sec_uids.push(sec_uid);
        }
        if sec_uids.len() >= 20 {
            break;
        }
    }
    for captures in aweme_regex.captures_iter(&body) {
        let Some(aweme_id) = captures.get(1).map(|value| value.as_str().to_string()) else {
            continue;
        };
        if seen_aweme_ids.insert(aweme_id.clone()) {
            aweme_ids.push(aweme_id);
        }
        if aweme_ids.len() >= 20 {
            break;
        }
    }

    let mut results = Vec::new();
    let mut seen_results = HashSet::new();
    for sec_uid in sec_uids {
        let mut pairs = common_query_pairs();
        pairs.push(("sec_user_id", sec_uid));
        let profile = match signed_get(DOUYIN_PROFILE_OTHER_API, pairs).await {
            Ok(profile) => profile,
            Err(error) => {
                warn!(error = %error, "校验备用抖音作者资料失败");
                continue;
            }
        };
        if ensure_douyin_status_ok(&profile, "校验抖音作者资料").is_err() {
            continue;
        }
        let Some(user) = profile.get("user") else {
            continue;
        };
        let Some(result) = user_to_search_result(user) else {
            continue;
        };
        if search_result_matches(&result, keyword) && seen_results.insert(result.channel_id.clone().unwrap_or_default())
        {
            results.push(result);
        }
    }
    for aweme_id in aweme_ids {
        let mut pairs = common_query_pairs();
        pairs.push(("aweme_id", aweme_id));
        let detail = match signed_get(DOUYIN_DETAIL_API, pairs).await {
            Ok(detail) => detail,
            Err(error) => {
                warn!(error = %error, "通过搜索作品反查抖音作者失败");
                continue;
            }
        };
        if ensure_douyin_status_ok(&detail, "校验抖音搜索作品").is_err() {
            continue;
        }
        let Some(author) = detail.pointer("/aweme_detail/author") else {
            continue;
        };
        let Some(result) = user_to_search_result(author) else {
            continue;
        };
        let Some(sec_uid) = result.channel_id.as_ref() else {
            continue;
        };
        if !search_result_matches(&result, keyword) || !seen_results.insert(sec_uid.clone()) {
            continue;
        }

        // 作品详情里的作者字段足以识别账号，但粉丝数等资料有时被裁剪；再用
        // profile/other 补全一次，失败时仍保留已由详情接口确认的结果。
        let mut profile_pairs = common_query_pairs();
        profile_pairs.push(("sec_user_id", sec_uid.clone()));
        let result = match signed_get(DOUYIN_PROFILE_OTHER_API, profile_pairs).await {
            Ok(profile) if ensure_douyin_status_ok(&profile, "补全抖音作者资料").is_ok() => {
                profile.get("user").and_then(user_to_search_result).unwrap_or(result)
            }
            Ok(_) => result,
            Err(error) => {
                warn!(error = %error, "补全搜索到的抖音作者资料失败");
                result
            }
        };
        results.push(result);
    }
    results.sort_by(|left, right| {
        search_result_score(right, keyword)
            .cmp(&search_result_score(left, keyword))
            .then_with(|| {
                right
                    .follower
                    .unwrap_or_default()
                    .cmp(&left.follower.unwrap_or_default())
            })
    });
    Ok(results)
}

fn normalized_search_text(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn search_result_score(result: &YouTubeSearchResult, keyword: &str) -> u8 {
    let keyword = normalized_search_text(keyword);
    let title = normalized_search_text(&result.title);
    let author = normalized_search_text(&result.author);
    if author == keyword && !author.is_empty() {
        5
    } else if title == keyword {
        4
    } else if title.starts_with(&keyword) {
        3
    } else if title.contains(&keyword) || author.contains(&keyword) {
        2
    } else if normalized_search_text(&result.description).contains(&keyword) {
        1
    } else {
        0
    }
}

fn search_result_matches(result: &YouTubeSearchResult, keyword: &str) -> bool {
    !normalized_search_text(keyword).is_empty() && search_result_score(result, keyword) > 0
}

fn ensure_douyin_status_ok(response: &serde_json::Value, action: &str) -> Result<()> {
    match response.get("status_code").and_then(value_as_i64) {
        Some(0) => Ok(()),
        Some(8) => bail!("{action}失败：抖音 Cookie 已失效，请在设置页重新导入"),
        Some(code) => bail!("{action}失败：抖音返回状态码 {code}"),
        None => bail!("{action}失败：抖音响应缺少状态码"),
    }
}

fn value_as_i64(value: &serde_json::Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|value| i64::try_from(value).ok()))
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

fn value_as_bool(value: &serde_json::Value) -> Option<bool> {
    value.as_bool().or_else(|| value_as_i64(value).map(|value| value != 0))
}

fn collect_user_infos<'a>(value: &'a serde_json::Value, users: &mut Vec<&'a serde_json::Value>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_user_infos(item, users);
            }
        }
        serde_json::Value::Object(object) => {
            if object.contains_key("sec_uid") || object.contains_key("sec_user_id") {
                users.push(value);
            }
            for (key, child) in object {
                // 用户搜索响应在不同 Web 版本中会包装成
                // data[].user_list[].user_info，也可能直接返回 user_info。
                if key == "user_info" && child.is_object() {
                    users.push(child);
                }
                collect_user_infos(child, users);
            }
        }
        _ => {}
    }
}

pub async fn get_douyin_source_videos(
    Query(request): Query<DouyinSourceVideosRequest>,
) -> Result<ApiResponse<SubmissionVideosResponse>, ApiError> {
    let page = request.page.unwrap_or(1).max(1);
    let page_size = request.page_size.unwrap_or(100).clamp(1, 200);
    let target_end = page.saturating_mul(page_size) as usize;
    let posts = fetch_source_posts(&request.source_type, &request.url, target_end.saturating_add(1), None).await?;
    let keyword = request
        .keyword
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);
    let start = ((page - 1) * page_size) as usize;
    let mut selected = posts
        .into_iter()
        .filter(|post| {
            keyword
                .as_ref()
                .is_none_or(|keyword| post.title.to_lowercase().contains(keyword))
        })
        .skip(start)
        .take(page_size as usize + 1)
        .collect::<Vec<_>>();
    let has_more = selected.len() > page_size as usize;
    selected.truncate(page_size as usize);
    let videos = selected
        .into_iter()
        .map(|post| SubmissionVideoInfo {
            bvid: post.id,
            title: post.title,
            author: (!post.uploader.trim().is_empty()).then_some(post.uploader),
            cover: post.thumbnail.unwrap_or_default(),
            pubtime: post.published_at.unwrap_or_default(),
            duration: post.duration_seconds.unwrap_or_default(),
            // 抖音 Web 接口对历史作品的 play_count 经常统一返回 0，
            // digg_count 才是稳定、真实的公开统计，因此这里按抖音语义展示点赞数。
            view: i32::try_from(post.digg_count).unwrap_or(i32::MAX),
            danmaku: 0,
            description: String::new(),
        })
        .collect::<Vec<_>>();
    let total = start as i64 + videos.len() as i64 + i64::from(has_more);
    Ok(ApiResponse::ok(SubmissionVideosResponse {
        videos,
        total,
        page,
        page_size,
    }))
}

pub async fn fetch_source_posts(
    source_type: &str,
    source_url: &str,
    limit: usize,
    stop_when_known: Option<&HashSet<String>>,
) -> Result<Vec<DouyinPost>> {
    match source_type.trim().to_ascii_lowercase().as_str() {
        "douyin" => {
            let sec_uid = resolve_sec_user_id(source_url).await?;
            let mut posts = fetch_posts_until(&sec_uid, limit, stop_when_known).await?;
            // 合并作者「日常」（story）：日常仅在抖音 App 有接口，网页版无入口。
            // 日常拉取失败不影响普通作品扫描，仅记录告警；成功则按 aweme_id 去重追加。
            // 移动端用户资料接口 2026-12 起对部分账号返回 200 空 body，这里优先复用
            // 作品列表里已有的 author.uid，避免每轮扫描都因取 uid 失败而报警告。
            let story_uid = posts.iter().find_map(|post| post.author_uid.clone());
            match fetch_user_stories(&sec_uid, story_uid.as_deref(), limit).await {
                Ok(stories) => {
                    // 「日常」是最近 7 天发布的最新内容，插入列表开头优先展示，
                    // 避免日常作品被分页 limit 截断到作品列表末尾。
                    let story_count = stories.len();
                    let mut known: HashSet<String> = posts.iter().map(|post| post.id.clone()).collect();
                    let mut merged = Vec::with_capacity(posts.len() + story_count);
                    for story in stories {
                        if known.insert(story.id.clone()) {
                            merged.push(story);
                        }
                    }
                    merged.extend(posts);
                    posts = merged;
                    info!(
                        sec_user_id = %sec_uid,
                        story_count,
                        total = posts.len(),
                        "抖音作者作品已合并「日常」列表"
                    );
                }
                Err(error) => warn!(
                    sec_user_id = %sec_uid,
                    error = %error,
                    "抖音作者「日常」拉取失败，已跳过（不影响作品扫描）"
                ),
            }
            Ok(posts)
        }
        "douyin_liked" => fetch_liked_posts(limit, stop_when_known).await,
        "douyin_collection" => {
            let id = resolve_collection_id(source_url).await?;
            fetch_collection_posts(&id, limit, stop_when_known).await
        }
        "douyin_watch_later" => fetch_watch_later_posts(limit, stop_when_known).await,
        "douyin_theater" => {
            let id = numeric_id(source_url).context("无法从放映厅详情链接识别专辑 ID")?;
            fetch_theater_posts(id, limit).await
        }
        "douyin_series" => {
            let id = numeric_id(source_url).context("无法从短剧链接识别短剧 ID")?;
            fetch_series_posts(id, limit).await
        }
        "douyin_mix" => {
            let id = resolve_mix_id(source_url).await?;
            // 合集按集号升序返回（新集追加在尾部），不能用「整页都已收录就停止」的
            // 增量策略 —— 那样第一页就会退出，永远扫不到新集。这里与 B 站合集
            // 保持一致：每轮全量枚举（合集通常几十到几百集，接口固定 15 条/页）。
            let _ = stop_when_known;
            fetch_mix_posts(&id, limit).await
        }
        value => bail!("不支持的抖音来源类型: {value}"),
    }
}

/// 从抖音收藏夹链接识别收藏夹 ID。
///
/// 移动端/网页分享链接常见两种形态：
///   - https://www.douyin.com/collection/{id}（可带 ?modal_id=... 等参数）
///   - https://v.douyin.com/xxxxx/（短链，需跟随跳转后再解析）
///
/// 优先精确匹配 path 中的 /collection/{数字id}，避免被 modal_id 等 query 参数误导；
/// 短链先跟随重定向拿到最终链接再解析。
async fn resolve_collection_id(source_url: &str) -> Result<String> {
    let trimmed = source_url.trim();
    if let Some(id) = collection_id_from_url(trimmed) {
        return Ok(id.to_string());
    }
    if let Some(id) = query_collection_id(trimmed) {
        return Ok(id.to_string());
    }
    // v.douyin.com 短链：跟随重定向后解析最终链接
    if trimmed.contains("v.douyin.com") {
        ensure_session()?;
        let client = client()?;
        let response = client.get(trimmed).send().await.context("打开抖音收藏夹分享链接失败")?;
        let final_url = response.url().clone();
        let final_url = final_url.as_str();
        if let Some(id) = collection_id_from_url(final_url) {
            return Ok(id.to_string());
        }
        if let Some(id) = query_collection_id(final_url) {
            return Ok(id.to_string());
        }
    }
    numeric_id(trimmed)
        .map(str::to_string)
        .context("无法从抖音收藏夹链接识别收藏夹 ID")
}

/// 精确匹配 path 段 /collection/{数字id}，不受 ?modal_id= 等 query 参数干扰。
fn collection_id_from_url(value: &str) -> Option<&str> {
    let path = value.split(['?', '#']).next().unwrap_or(value);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let index = parts.iter().position(|part| *part == "collection")?;
    let id = parts.get(index + 1)?;
    (!id.is_empty() && id.chars().all(|character| character.is_ascii_digit())).then_some(id)
}

/// 兜底：query 参数里的 collection_id。
fn query_collection_id(value: &str) -> Option<&str> {
    let query = value.split('?').nth(1)?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;

        (key == "collection_id" && !value.is_empty() && value.chars().all(|character| character.is_ascii_digit()))
            .then_some(value)
    })
}

/// 从抖音合集链接识别合集 ID。
///
/// 支持的形态（都是抖音实际会给出的）：
///   - `https://www.douyin.com/collection/{mix_id}`（网页合集页，可带 `?modal_id=...`）
///   - `https://www.iesdouyin.com/share/mix/detail/{mix_id}/?...`（App「分享」复制出来的链接）
///   - `https://www.douyin.com/mix/{mix_id}`
///   - query 里的 `mix_id` / `collection_id`
///   - `https://v.douyin.com/xxxxx/`（短链，跟随跳转后再解析）
///   - 纯数字 ID
///
/// 注意：抖音的 `收藏夹` 与 `合集` 共用 `/collection/{id}` 这一段路由，
/// 单看链接无法区分，类型由添加源时选择的来源类型决定。
pub(crate) async fn resolve_mix_id(source_url: &str) -> Result<String> {
    let trimmed = source_url.trim();
    if let Some(id) = mix_id_from_url(trimmed) {
        return Ok(id.to_string());
    }
    if trimmed.contains("v.douyin.com") {
        ensure_session()?;
        let client = client()?;
        let response = client.get(trimmed).send().await.context("打开抖音合集分享链接失败")?;
        let final_url = response.url().clone();
        if let Some(id) = mix_id_from_url(final_url.as_str()) {
            return Ok(id.to_string());
        }
    }
    numeric_id(trimmed)
        .map(str::to_string)
        .context("无法从抖音合集链接识别合集 ID，请使用合集链接或作者主页链接")
}

/// 精确匹配 path 段里的合集 id（`/collection/{id}`、`/mix/detail/{id}`），
/// 不受 `?modal_id=` 等 query 参数干扰；再兜底 query 里的 `mix_id` / `collection_id`。
fn mix_id_from_url(value: &str) -> Option<&str> {
    let path = value.split(['?', '#']).next().unwrap_or(value);
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    for keyword in ["collection", "mix"] {
        if let Some(index) = parts.iter().position(|part| *part == keyword) {
            // `/mix/detail/{id}` 中间夹着 `detail` 之类的非数字段，逐个向后找数字段。
            if let Some(id) = parts
                .iter()
                .skip(index + 1)
                .find(|part| !part.is_empty() && part.chars().all(|character| character.is_ascii_digit()))
            {
                return Some(id);
            }
        }
    }
    let query = value.split('?').nth(1)?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;

        (matches!(key, "mix_id" | "collection_id")
            && !value.is_empty()
            && value.chars().all(|character| character.is_ascii_digit()))
        .then_some(value)
    })
}

fn numeric_id(value: &str) -> Option<&str> {
    value
        .split(['?', '#', '/'])
        .rev()
        .find(|part| !part.is_empty() && part.chars().all(|character| character.is_ascii_digit()))
}

async fn current_user_ids() -> Result<(String, String)> {
    let response = signed_get(DOUYIN_PROFILE_SELF_API, common_query_pairs()).await?;
    ensure_douyin_status_ok(&response, "获取当前抖音账号")?;
    let user = response.get("user").context("抖音当前账号资料为空")?;
    Ok((
        text(user, &["uid"]).context("当前抖音账号缺少 uid")?,
        text(user, &["sec_uid", "sec_user_id"]).context("当前抖音账号缺少 sec_uid")?,
    ))
}

async fn fetch_liked_posts(limit: usize, stop_when_known: Option<&HashSet<String>>) -> Result<Vec<DouyinPost>> {
    let (_, sec_uid) = current_user_ids().await?;
    let mut cursor = 0i64;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let page_size = page_size_for(limit, posts.len());
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("sec_user_id", sec_uid.clone()),
            ("max_cursor", cursor.to_string()),
            ("min_cursor", "0".to_string()),
            ("whale_cut_token", String::new()),
            ("cut_version", "1".to_string()),
            ("count", page_size.to_string()),
        ]);
        let response = signed_get_without_webid(DOUYIN_FAVORITE_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取我的喜欢")?;
        let mut page_posts = Vec::new();
        let mut page_seen = HashSet::new();
        append_awemes(&response, "aweme_list", &mut page_posts, &mut page_seen);
        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress(
            "我的喜欢",
            &sec_uid,
            page_number,
            posts.len() + page_posts.len(),
            has_more,
        );
        // 增量优先：整页都是已知视频时提前停止翻页（与作者源一致），
        // 避免我的喜欢上千条时每轮全量翻页、拖慢扫描并触发限流。
        if all_posts_known(&page_posts, stop_when_known) {
            break;
        }
        for post in page_posts {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
        if posts.len() >= limit || !has_more {
            break;
        }
        let next = response.get("max_cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(posts)
}

/// 拉取抖音收藏夹作品。
///
/// 公开收藏夹用移动端接口匿名即可读取，不依赖登录 Cookie；但部分收藏夹是
/// 私有/需登录可见的，匿名请求会返回 status_code=4。此时若已导入抖音登录
/// 凭证，自动带 Cookie 重新拉取，保证私有收藏夹也能正常扫描。
async fn fetch_collection_posts(
    id: &str,
    limit: usize,
    stop_when_known: Option<&HashSet<String>>,
) -> Result<Vec<DouyinPost>> {
    match fetch_collection_posts_inner(id, limit, stop_when_known, None).await {
        Ok(posts) => Ok(posts),
        Err(anonymous_error) => {
            let Some(cookie) = optional_cookie_header() else {
                return Err(anyhow!(
                    "获取抖音收藏夹作品失败（{anonymous_error:#}）：该收藏夹可能为私有/需登录可见，请先在设置页导入抖音登录凭证后重试"
                ));
            };
            match fetch_collection_posts_inner(id, limit, stop_when_known, Some(&cookie)).await {
                Ok(posts) => Ok(posts),
                Err(cookie_error) => {
                    // 移动端接口对私有收藏夹/部分账号会直接返回空 body（EOF），带 Cookie 也救不回来；
                    // 网页端 `collects/video/list` 才是浏览器读取自己收藏夹的真实路径，需要登录 Cookie +
                    // secsdk 现场签名，私有收藏夹只能走这条路。
                    match fetch_collection_posts_web(id, limit, stop_when_known).await {
                        Ok(posts) => {
                            info!(
                                collection_id = id,
                                total = posts.len(),
                                "抖音移动端收藏夹接口不可用，已改用网页端签名接口读取收藏夹"
                            );
                            Ok(posts)
                        }
                        Err(web_error) => Err(anyhow!(
                            "获取抖音收藏夹作品失败：移动端匿名读取失败（{anonymous_error:#}），带 Cookie 重试失败（{cookie_error:#}），网页端签名读取也失败（{web_error:#}）。\
                             如果这是私有收藏夹，请确认已用电脑端登录助手完整传输抖音登录状态（只导入 cookies.txt 不含 secsdk 签名会话）"
                        )),
                    }
                }
            }
        }
    }
}

/// 网页端收藏夹作品列表（`web/collects/video/list`）。
///
/// 移动端接口只覆盖公开收藏夹；私有收藏夹必须带登录 Cookie 走网页端签名。
/// 网页端接口对 `webid` 的校验与「我的喜欢」类似，先带 webid、失败后再去掉 webid 重试一次。
async fn fetch_collection_posts_web(
    id: &str,
    limit: usize,
    stop_when_known: Option<&HashSet<String>>,
) -> Result<Vec<DouyinPost>> {
    let mut cursor = 0i64;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let page_size = page_size_for(limit, posts.len());
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("collects_id", id.to_string()),
            ("cursor", cursor.to_string()),
            ("count", page_size.to_string()),
        ]);
        let response = match signed_get(DOUYIN_COLLECTION_VIDEOS_API, pairs.clone()).await {
            Ok(response) => response,
            Err(with_webid_error) => signed_get_without_webid(DOUYIN_COLLECTION_VIDEOS_API, pairs)
                .await
                .with_context(|| {
                    format!("抖音网页端收藏夹作品接口带 webid 请求失败（{with_webid_error:#}），去 webid 重试也失败")
                })?,
        };
        ensure_douyin_status_ok(&response, "获取抖音收藏夹作品")?;
        let (page_posts, has_more, cursor_hint) = parse_collection_web_page(&response);
        log_douyin_scan_progress("收藏夹作品", id, page_number, posts.len() + page_posts.len(), has_more);
        if all_posts_known(&page_posts, stop_when_known) {
            break;
        }
        for post in page_posts {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
        if posts.len() >= limit || !has_more {
            break;
        }
        let next = cursor_hint.unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(posts)
}

/// 解析网页端收藏夹作品页：优先 `aweme_list`，兼容 `items`；`has_more` 兼容 0/1 与布尔。
fn parse_collection_web_page(response: &serde_json::Value) -> (Vec<DouyinPost>, bool, Option<i64>) {
    let mut posts = Vec::new();
    for item in response
        .get("aweme_list")
        .or_else(|| response.get("items"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(mut post) = parse_post(item) {
            post.episode_number = extract_episode_number(&post.title);
            posts.push(post);
        }
    }
    let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
    let cursor = response.get("cursor").and_then(value_as_i64);
    (posts, has_more, cursor)
}

async fn fetch_collection_posts_inner(
    id: &str,
    limit: usize,
    stop_when_known: Option<&HashSet<String>>,
    cookie: Option<&str>,
) -> Result<Vec<DouyinPost>> {
    // 移动端 collects/video/list 匿名即可读取任意公开收藏夹，不依赖登录 Cookie，
    // 因此这里不走网页版 signed_get（后者要求浏览器会话与 secsdk 签名）。
    // 私有收藏夹匿名会返回 status_code=4，由外层在已导入 Cookie 时带登录态重试。
    let client = reqwest::Client::builder()
        .user_agent(DOUYIN_MOBILE_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?;
    let mut cursor = 0i64;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let page_size = page_size_for(limit, posts.len());
        let mut pairs = mobile_device_params();
        pairs.extend([
            ("collects_id", id.to_string()),
            ("cursor", cursor.to_string()),
            ("count", page_size.to_string()),
        ]);
        let url = reqwest::Url::parse_with_params(DOUYIN_MOBILE_COLLECTION_VIDEOS_API, &pairs)?;
        let mut request = client.get(url).header(reqwest::header::ACCEPT, "application/json");
        if let Some(cookie) = cookie {
            request = request.header(reqwest::header::COOKIE, cookie);
        }
        let response = request.send().await.context("请求抖音移动端收藏夹作品接口失败")?;
        if !response.status().is_success() {
            bail!("抖音移动端收藏夹作品接口返回 HTTP {}", response.status());
        }
        let response: serde_json::Value = response.json().await.context("解析抖音移动端收藏夹作品响应失败")?;
        ensure_douyin_status_ok(&response, "获取抖音收藏夹作品")?;
        let mut page_posts = Vec::new();
        for item in response
            .get("aweme_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(post) = parse_post(item) {
                page_posts.push(post);
            }
        }
        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress("收藏夹作品", id, page_number, posts.len() + page_posts.len(), has_more);
        // 增量优先：整页都是已知视频时提前停止翻页
        if all_posts_known(&page_posts, stop_when_known) {
            break;
        }
        for mut post in page_posts {
            if seen.insert(post.id.clone()) {
                // 收藏夹没有可靠的返回顺序，集号从标题解析（如“第1集/第x话”）。
                post.episode_number = extract_episode_number(&post.title);
                posts.push(post);
            }
        }
        if posts.len() >= limit || !has_more {
            break;
        }
        let next = response.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(posts)
}

/// 移动端获取目标用户的数字 uid（「日常」story 接口使用 to_uid 而非 sec_uid）。
async fn mobile_user_uid(sec_uid: &str) -> Result<String> {
    let cookie = cookie_header()?;
    let client = reqwest::Client::builder()
        .user_agent(DOUYIN_MOBILE_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?;
    let mut pairs = mobile_device_params();
    pairs.push(("sec_user_id", sec_uid.to_string()));
    let url = reqwest::Url::parse_with_params(DOUYIN_MOBILE_PROFILE_API, &pairs)?;
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(reqwest::header::COOKIE, cookie)
        .send()
        .await
        .context("请求抖音移动端用户资料接口失败")?;
    if !response.status().is_success() {
        bail!("抖音移动端用户资料接口返回 HTTP {}", response.status());
    }
    let json: serde_json::Value = response.json().await.context("解析抖音移动端用户资料响应失败")?;
    ensure_douyin_status_ok(&json, "获取抖音作者 uid")?;
    json.get("user")
        .and_then(|user| text(user, &["uid"]))
        .context("抖音移动端用户资料缺少 uid")
}

/// 拉取抖音作者的「日常」（story）原始作品项（标准 aweme JSON）。
///
/// 日常仅在抖音 App 有接口（story/profile/list），网页版没有对应入口，因此
/// 必须携带登录 Cookie 请求移动端接口。最近 7 天在 active_data.data，更早的
/// 按月份在 month_list；分页去重后返回原始作品项，供扫描与下载详情复用。
///
/// uid 的解析顺序：调用方传入的 `author.uid`（来自同一作者的作品列表，零额外请求）
/// → 网页端作者主页接口 → 移动端用户资料接口（2026-12 起对部分账号返回 200 空 body，
/// 仅作最后兜底）。
async fn story_author_uid(sec_uid: &str, uid_hint: Option<&str>) -> Result<String> {
    if let Some(uid) = uid_hint.map(str::trim).filter(|uid| !uid.is_empty()) {
        return Ok(uid.to_string());
    }
    match web_user_uid(sec_uid).await {
        Ok(uid) => Ok(uid),
        Err(web_error) => match mobile_user_uid(sec_uid).await {
            Ok(uid) => Ok(uid),
            Err(mobile_error) => bail!("无法解析抖音作者 uid（网页端：{web_error:#}；移动端：{mobile_error:#}）"),
        },
    }
}

/// 网页端作者主页接口取数字 uid（与作者作品接口同一套签名/Cookie）。
async fn web_user_uid(sec_uid: &str) -> Result<String> {
    let pairs = vec![
        ("sec_user_id", sec_uid.to_string()),
        ("publish_video_strategy_type", "2".to_string()),
    ];
    let json = match signed_get(DOUYIN_WEB_USER_PROFILE_API, pairs.clone()).await {
        Ok(json) => json,
        Err(with_webid_error) => {
            debug!(error = %with_webid_error, "抖音网页端用户资料接口带 webid 失败，改用不带 webid 重试");
            signed_get_without_webid(DOUYIN_WEB_USER_PROFILE_API, pairs).await?
        }
    };
    ensure_douyin_status_ok(&json, "获取抖音作者 uid")?;
    json.get("user")
        .and_then(|user| text(user, &["uid"]))
        .context("抖音网页端用户资料缺少 uid")
}

async fn fetch_story_items(sec_uid: &str, uid_hint: Option<&str>, limit: usize) -> Result<Vec<serde_json::Value>> {
    let uid = story_author_uid(sec_uid, uid_hint).await?;
    let cookie = cookie_header()?;
    let client = reqwest::Client::builder()
        .user_agent(DOUYIN_MOBILE_USER_AGENT)
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()?;
    let mut offset = 0i64;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for page_index in 0..100 {
        let page_number = page_index + 1;
        let page_size = page_size_for(limit, items.len());
        let mut pairs = mobile_device_params();
        pairs.extend([
            ("to_uid", uid.clone()),
            ("offset", offset.to_string()),
            ("story_ttl", "7".to_string()),
            ("active_data_size", page_size.to_string()),
            ("month_data_size", "4".to_string()),
            ("insert_ids", String::new()),
            ("delete_ids", String::new()),
        ]);
        let url = reqwest::Url::parse_with_params(DOUYIN_MOBILE_STORY_API, &pairs)?;
        let response = client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::COOKIE, cookie.clone())
            .send()
            .await
            .context("请求抖音移动端日常接口失败")?;
        if !response.status().is_success() {
            bail!("抖音移动端日常接口返回 HTTP {}", response.status());
        }
        let json: serde_json::Value = response.json().await.context("解析抖音移动端日常响应失败")?;
        ensure_douyin_status_ok(&json, "获取抖音作者日常")?;
        for item in story_items(&json) {
            if let Some(id) = text(item, &["aweme_id", "group_id"]) {
                if seen.insert(id.to_string()) {
                    items.push(item.clone());
                }
            }
        }
        let has_more = json.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress("日常作品", sec_uid, page_number, items.len(), has_more);
        if items.len() >= limit {
            break;
        }
        let next = json.get("next_offset").and_then(value_as_i64).unwrap_or(offset);
        if next == offset || !has_more {
            break;
        }
        offset = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(items)
}

/// 拉取抖音作者的「日常」（story）作品列表。
async fn fetch_user_stories(sec_uid: &str, uid_hint: Option<&str>, limit: usize) -> Result<Vec<DouyinPost>> {
    let items = fetch_story_items(sec_uid, uid_hint, limit).await?;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        if let Some(post) = parse_post(item) {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
    }
    Ok(posts)
}

/// 提取日常接口返回的作品列表：最近 7 天在 active_data.data；
/// 更早的按月份分组在 month_list（可能为按月份嵌套的对象，防御性兼容）。
fn story_items(json: &serde_json::Value) -> Vec<&serde_json::Value> {
    let mut items = Vec::new();
    if let Some(data) = json
        .get("active_data")
        .and_then(|v| v.get("data"))
        .and_then(serde_json::Value::as_array)
    {
        items.extend(data.iter());
    }
    if let Some(months) = json.get("month_list").and_then(serde_json::Value::as_array) {
        for month in months {
            if let Some(data) = month.get("data").and_then(serde_json::Value::as_array) {
                items.extend(data.iter());
            } else if month.is_object() && !month.get("aweme_id").is_none() {
                // 扁平结构兜底：month_list 直接是 aweme 数组时，元素自身即作品。
                items.push(month);
            }
        }
    }
    items
}

async fn fetch_watch_later_posts(limit: usize, stop_when_known: Option<&HashSet<String>>) -> Result<Vec<DouyinPost>> {
    let mut offset = 0i64;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let page_size = page_size_for(limit, posts.len());
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("offset", offset.to_string()),
            ("count", page_size.to_string()),
            ("list_type", "0".to_string()),
            ("operate_type", "0".to_string()),
        ]);
        let response = signed_get(DOUYIN_WATCH_LATER_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音稍后再看")?;
        let mut page_posts = Vec::new();
        let mut page_seen = HashSet::new();
        append_awemes(&response, "items", &mut page_posts, &mut page_seen);
        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress(
            "稍后再看",
            "watch_later",
            page_number,
            posts.len() + page_posts.len(),
            has_more,
        );
        // 增量优先：整页都是已知视频时提前停止翻页
        if all_posts_known(&page_posts, stop_when_known) {
            break;
        }
        for post in page_posts {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
        if posts.len() >= limit || !has_more {
            break;
        }
        let next = response.get("offset").and_then(value_as_i64).unwrap_or(offset);
        offset = if next == offset {
            offset + i64::from(page_size)
        } else {
            next
        };
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(posts)
}

async fn fetch_theater_posts(id: &str, limit: usize) -> Result<Vec<DouyinPost>> {
    let items = fetch_theater_items(id).await?;
    let mut posts = Vec::new();
    for item in &items {
        if let Some(mut post) = parse_post(item) {
            // 放映厅接口返回顺序即剧集播放顺序。
            post.episode_number = i32::try_from(posts.len() + 1).ok();
            posts.push(post);
            if posts.len() >= limit {
                break;
            }
        }
    }
    Ok(posts)
}

/// 拉取放映厅全部剧集（原始 aweme），结果写入短时缓存供扫描与逐集详情复用。
async fn fetch_theater_items(album_id: &str) -> Result<Vec<serde_json::Value>> {
    if let Some(cached) = theater_items_cache().read().await.get(album_id).cloned() {
        if cached.fetched_at.elapsed() < CATALOG_CACHE_TTL {
            return Ok(cached.items);
        }
    }
    let mut pairs = common_query_pairs();
    pairs.push(("album_ids", album_id.to_string()));
    let response = signed_get(DOUYIN_THEATER_ITEMS_API, pairs).await?;
    // 该接口成功响应没有 status_code，与普通 aweme 接口不同；是否成功以
    // aweme_list 为准，保持和已经验证可用的放映厅扫描路径一致。
    let items = response
        .get("aweme_list")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    store_fresh_items_cache(theater_items_cache(), album_id.to_string(), items.clone()).await;
    Ok(items)
}

async fn fetch_series_posts(id: &str, limit: usize) -> Result<Vec<DouyinPost>> {
    let items = fetch_series_items(id).await?;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        if let Some(mut post) = parse_post(item) {
            if seen.insert(post.id.clone()) {
                // 短剧接口返回顺序即剧集播放顺序。
                post.episode_number = i32::try_from(posts.len() + 1).ok();
                posts.push(post);
                if posts.len() >= limit {
                    break;
                }
            }
        }
    }
    Ok(posts)
}

/// 拉取短剧完整剧集列表（原始 aweme），翻页之间套用翻页延迟；结果写入短时缓存，
/// 供扫描与逐集详情查找复用，避免每集都重新翻页。
async fn fetch_series_items(series_id: &str) -> Result<Vec<serde_json::Value>> {
    if let Some(cached) = series_items_cache().read().await.get(series_id).cloned() {
        if cached.fetched_at.elapsed() < CATALOG_CACHE_TTL {
            return Ok(cached.items);
        }
    }
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = 0i64;
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("series_id", series_id.to_string()),
            ("pull_type", "2".to_string()),
            ("cursor", cursor.to_string()),
            ("count", "50".to_string()),
        ]);
        let response = signed_get(DOUYIN_SERIES_ITEMS_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音短剧剧集")?;
        for item in response
            .get("aweme_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .cloned()
        {
            if let Some(id) = text(&item, &["aweme_id", "group_id"]) {
                if seen.insert(id) {
                    items.push(item);
                }
            }
        }
        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress("短剧剧集", series_id, page_number, items.len(), has_more);
        if !has_more {
            break;
        }
        let next = response.get("max_cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    store_fresh_items_cache(series_items_cache(), series_id.to_string(), items.clone()).await;
    Ok(items)
}

// ---------- 抖音合集（mix） ----------
//
// 抖音「合集」是作者把本人多个作品编成的一条有序列表（作者主页的「合集」标签），
// 与「收藏夹」(collects) 完全是两套东西：收藏夹收集别人的作品，合集是本人作品。
// 这里按 B 站合集模板实现：一个合集 = 一个源，集号用平台给的序号，
// 落盘为 `根目录/合集名/Season 01/S01E01 - 集标题.mp4`。

/// 合集元信息（对应 B 站 `CollectionInfo`）。
#[derive(Debug, Clone)]
pub struct DouyinMixInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub cover: Option<String>,
    /// 平台给出的「已更新到第几集」，等价于合集作品总数。
    pub episode_count: Option<i64>,
}

fn mix_info_from_value(value: &serde_json::Value) -> Option<DouyinMixInfo> {
    let id = text(value, &["mix_id"])?;
    let stats = value.get("statis").unwrap_or(&serde_json::Value::Null);
    Some(DouyinMixInfo {
        name: text(value, &["mix_name"])
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("合集 {id}")),
        description: text(value, &["desc"]).unwrap_or_default(),
        author: value
            .get("author")
            .and_then(|author| text(author, &["nickname", "unique_id"]))
            .unwrap_or_default(),
        cover: image_url(value.get("cover_url")),
        episode_count: integer(stats, &["updated_to_episode"]).filter(|count| *count > 0),
        id,
    })
}

fn mix_to_search_result(info: &DouyinMixInfo, fallback_author: &str) -> YouTubeSearchResult {
    let author = if info.author.trim().is_empty() {
        fallback_author.to_string()
    } else {
        info.author.clone()
    };
    YouTubeSearchResult {
        result_type: "douyin_mix".to_string(),
        title: info.name.clone(),
        author,
        youtube_url: format!("https://www.douyin.com/collection/{}", info.id),
        channel_id: Some(info.id.clone()),
        cover: info.cover.clone().unwrap_or_default(),
        description: match info.episode_count {
            Some(count) => format!("共 {count} 集"),
            None => info.description.clone(),
        },
        follower: info.episode_count,
    }
}

/// 合集详情。
///
/// 实测：传入不是合集的 id（例如收藏夹 id）时接口仍返回 `status_code=0`，
/// 只是没有 `mix_info`，因此以 `mix_info` 是否存在作为判定依据。
pub(crate) async fn fetch_mix_detail(mix_id: &str) -> Result<Option<DouyinMixInfo>> {
    let mut pairs = common_query_pairs();
    pairs.push(("mix_id", mix_id.to_string()));
    let response = signed_get(DOUYIN_MIX_DETAIL_API, pairs).await?;
    Ok(response.get("mix_info").and_then(mix_info_from_value))
}

/// 按 id 取合集条目（粘贴合集链接、建源校验时用）。
async fn fetch_mix_catalog_item(id: &str) -> Result<Option<YouTubeSearchResult>> {
    let Some(info) = fetch_mix_detail(id).await? else {
        return Ok(None);
    };
    Ok(Some(mix_to_search_result(&info, "")))
}

/// 拉取某个作者的全部合集（作者主页「合集」标签的数据源）。
async fn fetch_user_mixes(sec_uid: &str, fallback_nickname: &str) -> Result<Vec<YouTubeSearchResult>> {
    let mut cursor = 0i64;
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..20 {
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("sec_user_id", sec_uid.to_string()),
            ("count", "20".to_string()),
            ("cursor", cursor.to_string()),
        ]);
        let response = signed_get(DOUYIN_MIX_LIST_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音合集列表")?;
        for item in response
            .get("mix_infos")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(info) = mix_info_from_value(item) else {
                continue;
            };
            if !seen.insert(info.id.clone()) {
                continue;
            }
            results.push(mix_to_search_result(&info, fallback_nickname));
        }
        if !response.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = response.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(results)
}

/// 当前登录账号收藏的合集（B 站「关注的合集」对应入口）。
async fn fetch_favorite_mix_catalog() -> Result<Vec<YouTubeSearchResult>> {
    ensure_session()?;
    let mut cursor = 0i64;
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..50 {
        let mut pairs = common_query_pairs();
        pairs.extend([("count", "20".to_string()), ("cursor", cursor.to_string())]);
        let response = signed_get(DOUYIN_MIX_COLLECTION_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取收藏的合集")?;
        for item in response
            .get("mix_infos")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(info) = mix_info_from_value(item) else {
                continue;
            };
            if !seen.insert(info.id.clone()) {
                continue;
            }
            results.push(mix_to_search_result(&info, ""));
        }
        if !response.get("has_more").and_then(value_as_bool).unwrap_or(false) {
            break;
        }
        let next = response.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    Ok(results)
}

/// 按 UP 列出其全部合集。keyword 支持：作者主页链接、抖音号、昵称关键词。
/// 输入作者后列出该作者创建的合集；无关键词时由收藏合集接口提供默认列表。
async fn fetch_user_mix_catalog(keyword: &str) -> Result<Vec<YouTubeSearchResult>> {
    let trimmed = keyword.trim();
    let mut users: Vec<(String, String)> = Vec::new();
    if trimmed.contains('/') {
        let sec_uid = resolve_sec_user_id(trimmed).await?;
        users.push((sec_uid, String::new()));
    } else {
        let response = fetch_douyin_user_search(trimmed, false).await?;
        let mut raw_users = Vec::new();
        collect_user_infos(&response, &mut raw_users);
        for user in raw_users {
            if let Some(sec_uid) = text(user, &["sec_uid", "sec_user_id"]) {
                let nickname = text(user, &["nickname"]).unwrap_or_default();
                users.push((sec_uid, nickname));
            }
        }
        if users.is_empty() {
            bail!("未找到匹配的抖音作者：{trimmed}");
        }
    }
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    for (sec_uid, nickname) in users {
        for item in fetch_user_mixes(&sec_uid, &nickname).await? {
            if seen.insert(item.youtube_url.clone()) {
                results.push(item);
            }
        }
        if results.len() >= 60 {
            break;
        }
    }
    Ok(results)
}

/// 页级 `item_id_to_episode` 映射（接口以 JSON 字符串形式返回）。
fn mix_page_episode_map(response: &serde_json::Value) -> HashMap<String, i32> {
    let Some(raw) = response.get("item_id_to_episode") else {
        return HashMap::new();
    };
    let parsed = match raw {
        serde_json::Value::String(encoded) => serde_json::from_str::<serde_json::Value>(encoded).ok(),
        other => Some(other.clone()),
    };
    let mut map = HashMap::new();
    if let Some(serde_json::Value::Object(entries)) = parsed {
        for (id, value) in entries {
            if let Some(episode) = value_as_i64(&value).and_then(|episode| i32::try_from(episode).ok()) {
                if episode >= 1 {
                    map.insert(id, episode);
                }
            }
        }
    }
    map
}

/// 拉取合集作品（原始 aweme + 集号），结果写入短时缓存供扫描与逐集详情复用。
///
/// 合集作品接口每页固定 15 条、按集号升序返回，`count` 参数不生效，
/// 因此 `limit` 只用于提前停止，不影响单页容量。
async fn fetch_mix_items(mix_id: &str, limit: usize) -> Result<Vec<DouyinMixItem>> {
    if let Some(cached) = mix_items_cache().read().await.get(mix_id).cloned() {
        if cached.fetched_at.elapsed() < CATALOG_CACHE_TTL && (cached.complete || cached.items.len() >= limit) {
            return Ok(cached.items);
        }
    }
    let mut cursor = 0i64;
    let mut items: Vec<DouyinMixItem> = Vec::new();
    let mut seen = HashSet::new();
    let mut complete = true;
    for page_index in 0..1000 {
        let page_number = page_index + 1;
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("mix_id", mix_id.to_string()),
            ("cursor", cursor.to_string()),
            ("count", DOUYIN_MIX_PAGE_SIZE.to_string()),
        ]);
        let response = signed_get(DOUYIN_MIX_AWEME_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音合集作品")?;
        let page_episodes = mix_page_episode_map(&response);
        for aweme in response
            .get("aweme_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = text(aweme, &["aweme_id", "group_id"]) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            // 集号优先取作品自带的 mix_info.statis.current_episode，
            // 缺失时回退页级 item_id_to_episode 映射。
            let episode = aweme
                .get("mix_info")
                .and_then(|mix| mix.get("statis"))
                .and_then(|stats| integer(stats, &["current_episode"]))
                .and_then(|episode| i32::try_from(episode).ok())
                .filter(|episode| *episode >= 1)
                .or_else(|| page_episodes.get(&id).copied());
            items.push(DouyinMixItem {
                aweme: aweme.clone(),
                episode,
            });
        }
        let has_more = response.get("has_more").and_then(value_as_bool).unwrap_or(false);
        log_douyin_scan_progress("合集作品", mix_id, page_number, items.len(), has_more);
        if items.len() >= limit {
            complete = false;
            break;
        }
        if !has_more {
            break;
        }
        let next = response.get("cursor").and_then(value_as_i64).unwrap_or(cursor);
        if next == cursor {
            complete = false;
            break;
        }
        cursor = next;
        tokio::time::sleep(douyin_page_delay().await).await;
    }
    store_fresh_mix_items_cache(mix_id.to_string(), complete, items.clone()).await;
    Ok(items)
}

async fn fetch_mix_posts(id: &str, limit: usize) -> Result<Vec<DouyinPost>> {
    let items = fetch_mix_items(id, limit).await?;
    let mut posts = Vec::new();
    let mut seen = HashSet::new();
    for item in &items {
        let Some(mut post) = parse_post(&item.aweme) else {
            continue;
        };
        if !seen.insert(post.id.clone()) {
            continue;
        }
        post.episode_number = item.episode;
        posts.push(post);
        if posts.len() >= limit {
            break;
        }
    }
    Ok(posts)
}

fn page_size_for(limit: usize, loaded: usize) -> i32 {
    i32::try_from(limit.saturating_sub(loaded).min(50)).unwrap_or(50).max(1)
}

fn append_awemes(response: &serde_json::Value, key: &str, posts: &mut Vec<DouyinPost>, seen: &mut HashSet<String>) {
    for item in response
        .get(key)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(post) = parse_post(item) {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
    }
}

pub async fn resolve_sec_user_id(value: &str) -> Result<String> {
    ensure_session()?;
    let client = client()?;
    let response = client.get(value.trim()).send().await.context("打开抖音作者链接失败")?;
    let final_url = response.url().clone();
    let body = response.text().await.unwrap_or_default();
    let candidates = [final_url.as_str(), value, body.as_str()];
    let regex = Regex::new(r"(?:sec_user_id=|/user/)([A-Za-z0-9._~-]+)")?;
    for candidate in candidates {
        if let Some(value) = regex
            .captures(candidate)
            .and_then(|capture| capture.get(1))
            .map(|matched| matched.as_str().trim_end_matches('/'))
            .filter(|value| !value.is_empty())
        {
            return Ok(value.to_string());
        }
    }
    bail!("无法从抖音作者链接中识别 sec_user_id，请使用作者主页链接")
}

pub async fn fetch_profile(source_url: &str) -> Result<DouyinProfile> {
    let sec_uid = resolve_sec_user_id(source_url).await?;
    let mut pairs = common_query_pairs();
    pairs.push(("sec_user_id", sec_uid));
    let response = signed_get(DOUYIN_PROFILE_OTHER_API, pairs).await?;
    ensure_douyin_status_ok(&response, "获取抖音作者头像")?;
    let user = response.get("user").context("抖音作者资料为空")?;
    Ok(DouyinProfile {
        avatar_url: image_url(user.get("avatar_larger").or_else(|| user.get("avatar_thumb"))),
    })
}

/// 获取单个视频作品的原生详情。抖音 Web 详情接口会直接返回各档
/// MP4 播放地址，后续仍交给项目的统一下载器传输，不让 yt-dlp 接管下载。
pub(crate) async fn fetch_aweme_detail(aweme_id: &str) -> Result<serde_json::Value> {
    fetch_aweme_detail_with_control(aweme_id, None).await
}

/// 同 [`fetch_aweme_detail`]，但支持传入一个「对照作品」ID。
///
/// 详情接口 HTTP 200 + 空 body 既可能是作品不可访问（删除/私密），也可能是当前
/// 出口 IP 被风控 —— 单看这条错误分不开。调用方可以从同源已下载成功的作品里挑一条
/// 作为对照：对照能正常解析说明网络/账号没问题，只有当前作品不可访问；对照也解析
/// 不到说明是风控/网络问题，此时保留原始错误继续重试，避免风控期间把一堆正常作品
/// 误标成「已删除」。
pub(crate) async fn fetch_aweme_detail_with_control(
    aweme_id: &str,
    control_aweme_id: Option<&str>,
) -> Result<serde_json::Value> {
    ensure_session()?;
    let mut pairs = common_query_pairs();
    pairs.push(("aweme_id", aweme_id.to_string()));
    let response = match signed_get(DOUYIN_DETAIL_API, pairs).await {
        Ok(response) => response,
        Err(error) => {
            if is_empty_signed_response_error(&format!("{:#}", error)) {
                let control_available = match control_aweme_id {
                    Some(control_aweme_id) => Some(probe_aweme_detail_available(control_aweme_id).await),
                    None => None,
                };
                match classify_douyin_unavailable(control_available) {
                    DouyinEmptyAction::Unavailable => {
                        debug!(
                            target: "bili_sync_rs::douyin",
                            aweme_id,
                            ?control_aweme_id,
                            "抖音详情接口返回空响应，对照作品可正常解析，按作品不可访问处理"
                        );
                        bail!(douyin_detail_empty_error(true));
                    }
                    DouyinEmptyAction::RiskControl => {
                        debug!(
                            target: "bili_sync_rs::douyin",
                            aweme_id,
                            ?control_aweme_id,
                            error = %format!("{:#}", error),
                            "抖音详情接口持续空响应，对照作品也无法解析，疑似风控，本轮按可重试处理"
                        );
                        bail!(DOUYIN_RISK_CONTROL_MESSAGE);
                    }
                    DouyinEmptyAction::OriginalError => {
                        debug!(
                            target: "bili_sync_rs::douyin",
                            aweme_id,
                            ?control_aweme_id,
                            ?control_available,
                            "抖音详情接口返回空响应，无法确认只有本作品不可访问，按原始错误保留重试"
                        );
                    }
                }
            }
            return Err(error);
        }
    };
    let status = response
        .get("status_code")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    if status != 0 {
        bail!(
            "抖音作品详情接口返回错误 {status}：{}",
            text(&response, &["status_msg", "message"]).unwrap_or_default()
        );
    }
    if let Some(detail) = response
        .get("aweme_detail")
        .cloned()
        .filter(serde_json::Value::is_object)
    {
        return Ok(detail);
    }
    // 详情为空不一定就是 Cookie 问题：作者删除或把作品设为私密时，接口同样返回空详情。
    // 先探测登录状态，只有登录本身有问题时才提示重新导入 Cookie。
    let login_valid = probe_douyin_login().await == DouyinLoginProbe::Valid;
    bail!(douyin_detail_empty_error(login_valid))
}

/// 签名已通过但 body 为空：可能是作品被删/设私密（不可访问），也可能是当前出口
/// IP 被风控。单凭这条错误无法区分，调用方需再用对照作品探测才能定性。
fn is_empty_signed_response_error(message: &str) -> bool {
    message.contains("返回空响应：签名已通过但未返回数据")
}

/// 直接探测某个作品详情当前是否可解析（`aweme_detail` 是 object 才算可读）。
///
/// 只用于「对照作品」：正常作品在风控期间也可能空响应，所以调用方只在对照可读时
/// 才敢断言当前作品是被删除/设私密。不递归、不做登录探测。
pub(crate) async fn probe_aweme_detail_available(aweme_id: &str) -> bool {
    if ensure_session().is_err() {
        return false;
    }
    let mut pairs = common_query_pairs();
    pairs.push(("aweme_id", aweme_id.to_string()));
    match signed_get(DOUYIN_DETAIL_API, pairs).await {
        Ok(response) => response
            .get("aweme_detail")
            .and_then(serde_json::Value::as_object)
            .is_some(),
        Err(_) => false,
    }
}

/// 详情接口空响应时，如何上报本次失败。
///
/// 三种情况必须分开：只有当前作品不可访问（已删除/私密）、对照作品也拿不到
/// （疑似风控/网络问题）、没有对照可用（无法定性）。风控不该被当成「已删除」，
/// 否则正常作品会被误标；也不该按普通失败连打 4 次，那只会让风控更重。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DouyinEmptyAction {
    /// 对照作品能正常解析：只有当前作品不可访问，按「已删除/私密」上报（可被判为永久失败）。
    Unavailable,
    /// 对照作品也解析不到：疑似账号或出口 IP 被风控，本轮跳过、等下一轮扫描再试。
    RiskControl,
    /// 没有对照作品可用，无法区分：按原始错误返回，保留常规重试。
    OriginalError,
}

/// 疑似风控时对外的短文案（下载失败会把它写进 `error_message` 并只打一条 WARN）。
pub(crate) const DOUYIN_RISK_CONTROL_MESSAGE: &str =
    "抖音详情接口持续空响应，疑似账号或出口 IP 被风控，本轮跳过，等下一轮扫描再试";

/// 根据对照作品的探测结果决定空响应如何上报。
pub(crate) fn classify_douyin_unavailable(control_available: Option<bool>) -> DouyinEmptyAction {
    match control_available {
        Some(true) => DouyinEmptyAction::Unavailable,
        Some(false) => DouyinEmptyAction::RiskControl,
        None => DouyinEmptyAction::OriginalError,
    }
}

/// 判断错误信息是否表示「疑似风控」（而不是作品被删除或其它真错误）。
pub(crate) fn is_douyin_risk_control_error(message: &str) -> bool {
    message.contains("疑似账号或出口 IP 被风控")
}

/// 这类错误已经定性（已删除 / 疑似风控），再退回 yt-dlp 只会多打一条 WARN、
/// 多一次请求（风控期更糟），所以直接上抛原生错误。
fn should_skip_douyin_ytdlp_fallback(native_message: &str) -> bool {
    is_unavailable_work_error(native_message) || is_douyin_risk_control_error(native_message)
}

/// 详情接口返回空对象时的错误文案。
///
/// 登录状态正常说明不是 Cookie 问题，作品通常已被作者删除或设为私密；
/// 登录异常或无法判断时才提示重新导入 Cookie。
fn douyin_detail_empty_error(login_valid: bool) -> String {
    if login_valid {
        "抖音作品详情为空：登录状态正常，作品可能已被作者删除或设为私密（若确认作品仍在，可稍后重置重试）".to_string()
    } else {
        "抖音作品详情为空，请重新导入电脑浏览器刚导出的抖音 Cookie".to_string()
    }
}

/// 判断错误信息是否表示作品已不可访问（作者删除或设为私密）。
///
/// 这类错误重试也不会成功，外源下载循环据此直接判定为永久失败。
pub(crate) fn is_unavailable_work_error(message: &str) -> bool {
    message.contains("作品可能已被作者删除或设为私密")
}

/// 放映厅和短剧的列表接口本身已经返回完整 aweme（包括视频码率和播放地址）。
/// 这两类作品不应再强制经过普通 `aweme/detail`：后者会额外校验浏览器临时
/// challenge Cookie，即使同一登录状态能够正常读取关注列表和剧集列表，也可能
/// 对放映厅/短剧返回空详情。
pub(crate) async fn fetch_aweme_detail_for_source(
    source_type: &str,
    source_url: &str,
    aweme_id: &str,
    control_aweme_id: Option<&str>,
) -> Result<serde_json::Value> {
    ensure_session()?;
    let source_result = match source_type.trim().to_ascii_lowercase().as_str() {
        "douyin_theater" => {
            let album_id = numeric_id(source_url).context("无法从放映厅详情链接识别专辑 ID")?;
            fetch_theater_aweme_detail(album_id, aweme_id).await
        }
        "douyin_series" => {
            let series_id = numeric_id(source_url).context("无法从短剧链接识别短剧 ID")?;
            fetch_series_aweme_detail(series_id, aweme_id).await
        }
        "douyin_mix" => {
            let mix_id = resolve_mix_id(source_url).await?;
            fetch_mix_aweme_detail(&mix_id, aweme_id).await
        }
        _ => {
            if source_type == "douyin" {
                return fetch_douyin_author_detail(source_url, aweme_id, control_aweme_id).await;
            }
            fetch_aweme_detail_with_control(aweme_id, control_aweme_id)
                .await
                .map(Some)
        }
    };

    match source_result {
        Ok(Some(detail)) => Ok(detail),
        Ok(None) => fetch_aweme_detail_with_control(aweme_id, control_aweme_id)
            .await
            .with_context(|| format!("来源列表中未找到抖音作品 {aweme_id}，普通详情接口也不可用")),
        Err(source_error) => fetch_aweme_detail_with_control(aweme_id, control_aweme_id)
            .await
            .with_context(|| format!("读取抖音来源列表中的作品详情失败：{source_error:#}")),
    }
}

/// 抖音作者源的作品详情：普通 Web 详情接口优先；对「日常」（story）作品，
/// 普通详情接口会返回空详情（日常在独立的 story 数据空间），此时回退到
/// 移动端日常列表接口按 aweme_id 查找，让图文日常能拿到原图与配乐直链。
///
/// 另有一类「日常」短视频：详情接口成功返回，但 `video.play_addr.url_list`
/// 为空（条目本身不下发直链）。这类条目通常在 `share_post_origin_item` 里内嵌
/// 了带直链的原始投稿，优先用它的 `video` 替换；详情里也没有内嵌媒体时，再拉
/// 一次「日常」列表，按「时长 + 配乐」匹配同一作品的普通投稿后继续下载。
async fn fetch_douyin_author_detail(
    source_url: &str,
    aweme_id: &str,
    control_aweme_id: Option<&str>,
) -> Result<serde_json::Value> {
    match fetch_aweme_detail_with_control(aweme_id, control_aweme_id).await {
        Ok(detail) => {
            let has_images = detail
                .get("images")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|images| !images.is_empty());
            // 图集本来就正常（图片/配乐直链与视频无关），不要为它多发一次日常列表请求。
            if has_images {
                return Ok(detail);
            }
            // 详情自带自己的直链或内嵌的原始投稿时直接用，不必再请求列表。
            if let Some(resolved) = douyin_detail_with_embedded_media(&detail) {
                return Ok(resolved);
            }
            Ok(resolve_douyin_story_media(source_url, &detail).await)
        }
        Err(regular_error) => {
            let fallback = async {
                let sec_uid = resolve_sec_user_id(source_url).await?;
                let items = fetch_story_items(&sec_uid, None, 200).await?;
                let item = find_aweme_in_items(&items, aweme_id).context("日常列表中没有找到该作品")?;
                Ok::<serde_json::Value, anyhow::Error>(douyin_list_item_with_media(&item, &items))
            }
            .await;
            match fallback {
                Ok(item) => Ok(item),
                Err(fallback_error) => {
                    debug!(
                        aweme_id,
                        fallback_error = %fallback_error,
                        "抖音作者「日常」详情回退失败，返回普通详情接口错误"
                    );
                    Err(regular_error)
                }
            }
        }
    }
}

fn find_aweme_in_items(items: &[serde_json::Value], aweme_id: &str) -> Option<serde_json::Value> {
    items
        .iter()
        .find(|item| text(item, &["aweme_id", "group_id"]).as_deref() == Some(aweme_id))
        .cloned()
}

/// 判断一条抖音作品 JSON 是否带有可直接下载的播放地址。
///
/// 「日常」短视频（`is_story=1` / `aweme_type=109`）的条目经常只有
/// `play_addr.uri`，`url_list` 为空；这里统一检查常见的播放地址字段。
/// 判断 `video` 对象里是否带有可下载的 http 直链。
fn douyin_video_has_playable_media(video: &serde_json::Value) -> bool {
    let direct = ["play_addr", "play_addr_h264", "play_addr_265", "download_addr"]
        .into_iter()
        .any(|key| !urls_from_value(video.get(key)).is_empty());
    direct
        || video
            .get("bit_rate")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .any(|entry| !urls_from_value(entry.get("play_addr")).is_empty())
}

/// 取「日常」条目内嵌的原始投稿（普通投稿）对象：`share_post_origin_item`。
fn douyin_share_post_origin_item(item: &serde_json::Value) -> Option<&serde_json::Value> {
    item.get("share_post_origin_item").filter(|origin| origin.is_object())
}

/// 条目是否带有可下载媒体：自己的 `video`，或内嵌原始投稿的 `video`。
fn douyin_item_has_playable_media(item: &serde_json::Value) -> bool {
    let own = item.get("video").is_some_and(douyin_video_has_playable_media);
    own || douyin_share_post_origin_item(item)
        .and_then(|origin| origin.get("video"))
        .is_some_and(douyin_video_has_playable_media)
}

/// 用内嵌原始投稿的 `video` 替换「日常」条目的视频信息，保留原有元数据。
///
/// 标题等元数据仍沿用「日常」条目；只有条目标题为空时才用原始投稿的 `desc` 补全。
fn with_douyin_origin_media(story: &serde_json::Value, origin: &serde_json::Value) -> serde_json::Value {
    let mut merged = story.clone();
    let Some(object) = merged.as_object_mut() else {
        return merged;
    };
    if let Some(video) = origin.get("video") {
        object.insert("video".to_string(), video.clone());
    }
    let story_desc_empty = text(story, &["desc"]).is_none_or(|desc| desc.trim().is_empty());
    if story_desc_empty {
        if let Some(desc) = text(origin, &["desc"]) {
            object.insert("desc".to_string(), serde_json::Value::String(desc));
        }
    }
    merged
}

/// 条目自身没有直链、但内嵌的原始投稿有可下载媒体时，返回补好 `video` 的条目副本。
///
/// 命中时打 INFO 日志（带 `story_aweme_id` 与 `origin_aweme_id`），否则返回 `None`。
fn douyin_item_with_embedded_origin_media(item: &serde_json::Value) -> Option<serde_json::Value> {
    if item.get("video").is_some_and(douyin_video_has_playable_media) {
        return None;
    }
    let origin = douyin_share_post_origin_item(item)?;
    if !origin.get("video").is_some_and(douyin_video_has_playable_media) {
        return None;
    }
    let story_aweme_id = text(item, &["aweme_id", "group_id"]).unwrap_or_default();
    let origin_aweme_id = text(origin, &["aweme_id", "group_id"]).unwrap_or_default();
    info!(
        target: "bili_sync_rs::douyin",
        story_aweme_id = %story_aweme_id,
        origin_aweme_id = %origin_aweme_id,
        "抖音「日常」短视频无直链，已使用内嵌的原始投稿播放地址"
    );
    Some(with_douyin_origin_media(item, origin))
}

/// 详情对象自身可用（自己的直链或内嵌原始投稿）时返回可用条目，否则返回 `None`，
/// 表示还需要再拉一次「日常」列表。
fn douyin_detail_with_embedded_media(detail: &serde_json::Value) -> Option<serde_json::Value> {
    if detail.get("video").is_some_and(douyin_video_has_playable_media) {
        return Some(detail.clone());
    }
    douyin_item_with_embedded_origin_media(detail)
}

/// 给「日常」条目补上可下载媒体：自身直链 → 内嵌原始投稿 → 顶层列表启发式匹配。
///
/// 全部不中时原样返回条目，让上层沿用原有错误信息与登录过期提示。
fn douyin_list_item_with_media(item: &serde_json::Value, items: &[serde_json::Value]) -> serde_json::Value {
    if item.get("video").is_some_and(douyin_video_has_playable_media) {
        return item.clone();
    }
    if let Some(media) = douyin_item_with_embedded_origin_media(item) {
        return media;
    }
    let story_aweme_id = text(item, &["aweme_id", "group_id"]).unwrap_or_default();
    let Some(twin) = find_douyin_story_media_twin(items, item) else {
        debug!(
            target: "bili_sync_rs::douyin",
            aweme_id = %story_aweme_id,
            "抖音「日常」短视频无直链，也未找到可用的普通投稿"
        );
        return item.clone();
    };
    let twin_aweme_id = text(&twin, &["aweme_id", "group_id"]).unwrap_or_default();
    info!(
        target: "bili_sync_rs::douyin",
        story_aweme_id = %story_aweme_id,
        twin_aweme_id = %twin_aweme_id,
        "抖音「日常」短视频无直链，已匹配同一作品的普通投稿"
    );
    with_douyin_media_from(item, &twin)
}

/// 是否为「日常」（story）作品条目。
fn douyin_item_is_story_item(item: &serde_json::Value) -> bool {
    item.get("is_story").and_then(value_as_bool).unwrap_or(false) || integer(item, &["aweme_type"]) == Some(109)
}

fn douyin_item_duration_ms(item: &serde_json::Value) -> Option<i64> {
    item.pointer("/video/duration").and_then(serde_json::Value::as_i64)
}

fn douyin_item_music_id(item: &serde_json::Value) -> Option<String> {
    text(item.get("music")?, &["id"])
}

/// 在「日常」列表里为无直链的短视频寻找同一作品的普通投稿。
///
/// 匹配条件：不是「日常」条目、有可用播放地址、`video.duration` 与配乐
/// `music.id` 都与目标完全一致。只有唯一候选（或存在 `desc` 完全一致的
/// 候选）时才返回，避免把不同作品错配到一起。
fn find_douyin_story_media_twin(items: &[serde_json::Value], story: &serde_json::Value) -> Option<serde_json::Value> {
    let duration = douyin_item_duration_ms(story)?;
    let music_id = douyin_item_music_id(story)?;
    let story_id = text(story, &["aweme_id", "group_id"]);
    let candidates = items
        .iter()
        .filter(|item| {
            let same_id = match (&story_id, text(item, &["aweme_id", "group_id"])) {
                (Some(story_id), Some(item_id)) => story_id == &item_id,
                _ => false,
            };
            !same_id
                && !douyin_item_is_story_item(item)
                && douyin_item_has_playable_media(item)
                && douyin_item_duration_ms(item) == Some(duration)
                && douyin_item_music_id(item).as_deref() == Some(music_id.as_str())
        })
        .cloned()
        .collect::<Vec<_>>();
    match candidates.as_slice() {
        [] => None,
        [only] => Some(only.clone()),
        _ => {
            let story_desc = text(story, &["desc"]);
            let matched = candidates
                .iter()
                .filter(|item| text(item, &["desc"]) == story_desc)
                .cloned()
                .collect::<Vec<_>>();
            match matched.as_slice() {
                [only] => Some(only.clone()),
                _ => None,
            }
        }
    }
}

/// 用带直链作品的 `video` 字段替换「日常」条目的视频信息，保留原有元数据。
fn with_douyin_media_from(target: &serde_json::Value, media: &serde_json::Value) -> serde_json::Value {
    let Some(video) = media.get("video") else {
        return media.clone();
    };
    let mut merged = target.clone();
    if let Some(object) = merged.as_object_mut() {
        object.insert("video".to_string(), video.clone());
    }
    merged
}

/// 「日常」短视频详情没有播放地址时，从同一作者的日常列表里找可下载的同款作品。
///
/// 优先用列表里同一条目的直链；否则按「时长 + 配乐」匹配同一作品的普通投稿。
/// 任何一步失败都只记 debug 并返回 `None`，让调用方继续沿用普通详情。
/// 「日常」短视频没有直链时，拉取作者的「日常」列表，再补上可下载媒体。
///
/// 优先使用列表里同一条目自身或它内嵌的原始投稿；都不可用时才用
/// 「时长 + 配乐」启发式匹配普通投稿。任何一步失败都原样返回详情。
async fn resolve_douyin_story_media(source_url: &str, detail: &serde_json::Value) -> serde_json::Value {
    let aweme_id = text(detail, &["aweme_id", "group_id"]).unwrap_or_default();
    let sec_uid = match resolve_sec_user_id(source_url).await {
        Ok(sec_uid) => sec_uid,
        Err(error) => {
            debug!(
                target: "bili_sync_rs::douyin",
                aweme_id,
                error = %error,
                "抖音「日常」短视频缺少播放地址，解析作者失败"
            );
            return detail.clone();
        }
    };
    let items = match fetch_story_items(&sec_uid, None, 200).await {
        Ok(items) => items,
        Err(error) => {
            debug!(
                target: "bili_sync_rs::douyin",
                aweme_id,
                error = %error,
                "抖音「日常」短视频缺少播放地址，获取日常列表失败"
            );
            return detail.clone();
        }
    };
    match find_aweme_in_items(&items, &aweme_id) {
        Some(item) => douyin_list_item_with_media(&item, &items),
        None => douyin_list_item_with_media(detail, &items),
    }
}

async fn fetch_theater_aweme_detail(album_id: &str, aweme_id: &str) -> Result<Option<serde_json::Value>> {
    let items = fetch_theater_items(album_id).await?;
    Ok(find_aweme_in_items(&items, aweme_id))
}

async fn fetch_series_aweme_detail(series_id: &str, aweme_id: &str) -> Result<Option<serde_json::Value>> {
    let items = fetch_series_items(series_id).await?;
    Ok(find_aweme_in_items(&items, aweme_id))
}

/// 合集作品的详情：直接用合集作品接口返回的完整 aweme（含播放地址），
/// 避免再走一次普通 `aweme/detail`（该接口对临时 challenge Cookie 更敏感）。
async fn fetch_mix_aweme_detail(mix_id: &str, aweme_id: &str) -> Result<Option<serde_json::Value>> {
    let items = fetch_mix_items(mix_id, usize::MAX).await?;
    Ok(items
        .into_iter()
        .find(|item| text(&item.aweme, &["aweme_id", "group_id"]).as_deref() == Some(aweme_id))
        .map(|item| item.aweme))
}

/// 获取抖音点播作品的时间轴弹幕。Web 端按 32 秒窗口返回弹幕，因此这里
/// 完整遍历视频时长并按 danmaku_id 去重，避免只保存首屏弹幕。
pub(crate) async fn fetch_aweme_danmaku(aweme_id: &str, duration_seconds: i32) -> Result<Vec<DouyinDanmaku>> {
    ensure_session()?;
    let duration_ms = i64::from(duration_seconds.max(1)).saturating_mul(1000);
    let mut start_time = 0i64;
    let mut seen = HashSet::new();
    let mut danmaku = Vec::new();

    while start_time < duration_ms.max(32_000) {
        let end_time = start_time.saturating_add(32_000);
        let mut pairs = common_query_pairs();
        pairs.extend([
            ("item_id", aweme_id.to_string()),
            ("duration", duration_ms.to_string()),
            ("start_time", start_time.to_string()),
            ("end_time", end_time.to_string()),
        ]);
        let response = signed_get(DOUYIN_DANMAKU_API, pairs).await?;
        ensure_douyin_status_ok(&response, "获取抖音视频弹幕")?;
        for item in response
            .get("danmaku_list")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(id) = text(item, &["danmaku_id"]) else {
                continue;
            };
            let Some(content) = text(item, &["text"]).filter(|value| !value.trim().is_empty()) else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            danmaku.push(DouyinDanmaku {
                danmaku_id: id,
                user_id: text(item, &["user_id"]).unwrap_or_default(),
                offset_time: item
                    .get("offset_time")
                    .and_then(serde_json::Value::as_i64)
                    .and_then(|value| i32::try_from(value).ok())
                    .unwrap_or_default()
                    .max(0),
                text: content,
                digg_count: integer(item, &["digg_count"]).unwrap_or_default(),
            });
        }
        start_time = response
            .get("end_time")
            .and_then(serde_json::Value::as_i64)
            .filter(|next| *next > start_time)
            .unwrap_or(end_time);
        // 弹幕按 32 秒窗口分页请求，窗口之间加入短间隔，避免背靠背突发。
        tokio::time::sleep(douyin_danmaku_delay().await).await;
    }
    danmaku.sort_by_key(|item| item.offset_time);
    Ok(danmaku)
}

async fn fetch_posts_until(
    sec_uid: &str,
    limit: usize,
    stop_when_known: Option<&HashSet<String>>,
) -> Result<Vec<DouyinPost>> {
    let mut cursor = 0i64;
    let mut posts = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut page_number = 0usize;
    loop {
        page_number += 1;
        let page = fetch_post_page(sec_uid, cursor, 18).await?;
        let has_more = page.has_more;
        // 作品按发布时间倒序返回：整页都是已知视频时，后续页面必然也已收录，
        // 提前停止翻页，避免每轮全量枚举几十页触发 aweme/post 限流。
        if all_posts_known(&page.posts, stop_when_known) {
            log_douyin_scan_progress("作者作品", sec_uid, page_number, posts.len(), has_more);
            break;
        }
        for post in page.posts {
            if seen.insert(post.id.clone()) {
                posts.push(post);
            }
        }
        log_douyin_scan_progress("作者作品", sec_uid, page_number, posts.len(), has_more);
        if posts.len() >= limit || !has_more || page.cursor == cursor {
            break;
        }
        cursor = page.cursor;
        tokio::time::sleep(douyin_page_delay().await).await;
        if posts.len() > 20_000 {
            warn!(sec_user_id = sec_uid, "抖音作者作品超过 20000 条，停止继续枚举");
            break;
        }
    }
    Ok(posts)
}

/// 该页作品是否全部属于已知集合（用于增量扫描提前停止翻页）。
fn all_posts_known(posts: &[DouyinPost], known: Option<&HashSet<String>>) -> bool {
    match known {
        Some(known) if !known.is_empty() => !posts.is_empty() && posts.iter().all(|post| known.contains(&post.id)),
        _ => false,
    }
}

async fn fetch_post_page(sec_uid: &str, cursor: i64, count: i32) -> Result<PostPage> {
    ensure_session()?;
    let mut pairs = common_query_pairs();
    pairs.extend([
        ("sec_user_id", sec_uid.to_string()),
        ("max_cursor", cursor.to_string()),
        ("locate_query", "false".to_string()),
        ("show_live_replay_strategy", "1".to_string()),
        ("need_time_list", "1".to_string()),
        ("time_list_query", "0".to_string()),
        ("whale_cut_token", String::new()),
        ("cut_version", "1".to_string()),
        ("count", count.to_string()),
        ("publish_video_strategy_type", "2".to_string()),
        ("from_user_page", "1".to_string()),
    ]);
    let response = signed_get(DOUYIN_POST_API, pairs).await?;
    if response
        .get("status_code")
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|status| status != 0)
    {
        bail!(
            "抖音作品接口返回错误 {}：{}",
            response
                .get("status_code")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1),
            text(&response, &["status_msg", "message"]).unwrap_or_default()
        );
    }
    let awemes = response
        .get("aweme_list")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let posts = awemes.iter().filter_map(parse_post).collect::<Vec<_>>();
    Ok(PostPage {
        posts,
        has_more: response
            .get("has_more")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or_default()
            != 0,
        cursor: response
            .get("max_cursor")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(cursor),
    })
}

fn parse_post(item: &serde_json::Value) -> Option<DouyinPost> {
    let is_image_post = item
        .get("images")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|images| !images.is_empty());
    let is_story = item
        .get("is_story")
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|value| value > 0)
        || text(item, &["is_story"]).is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    let id = text(item, &["aweme_id", "group_id"])?;
    let author = item.get("author");
    let timestamp = item.get("create_time").and_then(serde_json::Value::as_i64);
    Some(DouyinPost {
        url: format!("https://www.douyin.com/video/{id}"),
        id,
        title: text(item, &["desc"])
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "无标题".to_string()),
        uploader: author
            .and_then(|value| text(value, &["nickname", "unique_id"]))
            .unwrap_or_default(),
        author_uid: author.and_then(|value| text(value, &["uid"])),
        thumbnail: if is_image_post {
            item.get("images")
                .and_then(serde_json::Value::as_array)
                .and_then(|images| images.first())
                .and_then(|image| image_url(Some(image)))
        } else {
            item.get("video")
                .and_then(|video| image_url(video.get("cover").or_else(|| video.get("origin_cover"))))
        },
        published_at: timestamp
            .and_then(|value| chrono::DateTime::from_timestamp(value, 0).map(|date| date.format("%Y%m%d").to_string())),
        timestamp,
        duration_seconds: if is_image_post {
            item.get("music")
                .and_then(|music| integer(music, &["duration"]))
                .and_then(|duration| i32::try_from(duration).ok())
        } else {
            item.get("duration")
                .and_then(serde_json::Value::as_i64)
                .and_then(|duration| i32::try_from((duration + 500) / 1000).ok())
        },
        digg_count: item
            .get("statistics")
            .and_then(|statistics| integer(statistics, &["digg_count"]))
            .unwrap_or_default(),
        is_image_post,
        is_story,
        episode_number: None,
    })
}

/// 从抖音作品标题解析集号（如“第1集”“第10话”“EP 03”“E12”）。
/// 解析失败返回 None，由调用方决定是否按普通视频处理。
fn extract_episode_number(title: &str) -> Option<i32> {
    static EPISODE_RE: OnceLock<Regex> = OnceLock::new();
    let re = EPISODE_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:第\s*([0-9]{1,4})\s*(?:集|话|期|回|章|节|部)|(?:^|[^0-9])[Ee][Pp]\s*[.:]?\s*([0-9]{1,4})(?:\s|$|[^0-9]))")
            .expect("集号正则必须有效")
    });
    let captures = re.captures(title)?;
    captures
        .get(1)
        .or_else(|| captures.get(2))
        .and_then(|matched| matched.as_str().parse().ok())
        .filter(|value| *value >= 1 && *value <= 9999)
}

fn common_query_pairs() -> Vec<(&'static str, String)> {
    let pairs = vec![
        ("device_platform", "webapp".to_string()),
        ("aid", "6383".to_string()),
        ("channel", "channel_pc_web".to_string()),
        ("update_version_code", "170400".to_string()),
        ("pc_client_type", "1".to_string()),
        ("pc_libra_divert", "Windows".to_string()),
        ("support_h265", "1".to_string()),
        ("support_dash", "0".to_string()),
        ("version_code", "290100".to_string()),
        ("version_name", "29.1.0".to_string()),
        ("cookie_enabled", "true".to_string()),
        ("screen_width", "1920".to_string()),
        ("screen_height", "1080".to_string()),
        ("browser_language", "zh-CN".to_string()),
        ("browser_platform", "Win32".to_string()),
        ("browser_name", "Edge".to_string()),
        ("browser_version", "131.0.0.0".to_string()),
        ("browser_online", "true".to_string()),
        ("engine_name", "Blink".to_string()),
        ("engine_version", "131.0.0.0".to_string()),
        ("os_name", "Windows".to_string()),
        ("os_version", "10".to_string()),
        ("cpu_core_num", "12".to_string()),
        ("device_memory", "8".to_string()),
        ("platform", "PC".to_string()),
        ("downlink", "10".to_string()),
        ("effective_type", "4g".to_string()),
        ("round_trip_time", "50".to_string()),
    ];
    pairs
}

async fn signed_get(base_url: &str, pairs: Vec<(&str, String)>) -> Result<serde_json::Value> {
    signed_get_impl(base_url, pairs, true).await
}

/// 我的喜欢接口会严格校验 webid 必须绑定当前登录会话，而浏览器导出的
/// cookies.txt 不包含 webid，项目自生成的 webid 与该会话不匹配，导致
/// favorite 接口返回 HTTP 200 空响应。实测移除 webid 后该接口恢复正常，
/// 因此为它提供不带 webid 的变体（a_bogus 按实际参数重新生成）。
async fn signed_get_without_webid(base_url: &str, pairs: Vec<(&str, String)>) -> Result<serde_json::Value> {
    signed_get_impl(base_url, pairs, false).await
}

/// 接口中文名（用于错误提示）。
fn endpoint_display_name(base_url: &str) -> &'static str {
    if base_url.starts_with(DOUYIN_FAVORITE_API) {
        "我的喜欢"
    } else if base_url.starts_with(DOUYIN_COLLECTIONS_API) {
        "收藏夹列表"
    } else if base_url.starts_with(DOUYIN_COLLECTION_VIDEOS_API) {
        "收藏夹作品"
    } else if base_url.starts_with(DOUYIN_MIX_LIST_API) {
        "合集列表"
    } else if base_url.starts_with(DOUYIN_MIX_COLLECTION_API) {
        "收藏的合集"
    } else if base_url.starts_with(DOUYIN_MIX_DETAIL_API) {
        "合集详情"
    } else if base_url.starts_with(DOUYIN_MIX_AWEME_API) {
        "合集作品"
    } else if base_url.starts_with(DOUYIN_POST_API) {
        "抖音作者作品接口"
    } else if base_url.starts_with(DOUYIN_DETAIL_API) {
        "抖音作品详情接口"
    } else if base_url.starts_with(DOUYIN_WEB_USER_PROFILE_API) {
        "抖音作者主页接口"
    } else {
        "抖音 Web API"
    }
}

/// 需要 Node 现场签名（secsdk x-secsdk-web-signature）的受保护抖音接口。
/// 收藏夹列表/收藏夹作品/我的喜欢三个接口实测只需 secsdk 签名 + 完整登录 Cookie：
/// 附加 a_bogus 必须字节级有效，项目无法生成有效值，无效的 a_bogus 反而会被 Turing
/// 静默丢弃（HTTP 200 空响应），因此这三个接口不再生成 a_bogus。
/// 作者作品接口（aweme/post，添加源历史选择/作者扫描走这里）自 2026-09 起也被
/// 抖音 Argus 逐步纳入同类风控校验：同一会话下旧 f2 移植的 a_bogus 已有约半数
/// 请求被拒绝（HTTP 403 Signature Not Found），改用官方 secsdk 现场签名后连续
/// 请求全部通过。因此作者作品接口在已同步 secsdk 会话时同样优先走 SDK 签名，
/// 仅在未同步 secsdk 会话时回退旧算法（见 endpoint_allows_legacy_abogus_fallback）。
///
/// 作品详情接口（aweme/detail，下载视频时解析直链走这里）随后也出现同样症状：
/// 同一个已同步 secsdk 的会话下，作者作品接口（SDK 签名）连续通过，详情接口
/// （旧 a_bogus）频繁 HTTP 403，表现为「新加一个源、里面的视频成批下载失败、
/// 重试满次数后停在失败」。因此详情接口也纳入 SDK 签名列表。
fn endpoint_needs_sdk_signature(base_url: &str) -> bool {
    base_url.starts_with(DOUYIN_FAVORITE_API)
        || base_url.starts_with(DOUYIN_COLLECTIONS_API)
        || base_url.starts_with(DOUYIN_COLLECTION_VIDEOS_API)
        || base_url.starts_with(DOUYIN_MIX_LIST_API)
        || base_url.starts_with(DOUYIN_MIX_COLLECTION_API)
        || base_url.starts_with(DOUYIN_MIX_DETAIL_API)
        || base_url.starts_with(DOUYIN_MIX_AWEME_API)
        || base_url.starts_with(DOUYIN_POST_API)
        || base_url.starts_with(DOUYIN_DETAIL_API)
        || base_url.starts_with(DOUYIN_WEB_USER_PROFILE_API)
}

/// 是否允许在未同步 secsdk 会话时回退旧版纯 Rust a_bogus 签名。
/// 我的喜欢/收藏夹接口附加无效 a_bogus 会被 Turing 静默丢弃（HTTP 200 空响应），
/// 没有 secsdk 时必须直接给出明确报错；作者作品接口与作品详情接口历史上接受旧签名，
/// 仅把它们作为「只导入了 cookies.txt」用户的尽力而为回退保留，仍可能被风控拒绝。
fn endpoint_allows_legacy_abogus_fallback(base_url: &str) -> bool {
    base_url.starts_with(DOUYIN_POST_API) || base_url.starts_with(DOUYIN_DETAIL_API)
}

/// 无 secsdk 会话时的旧签名回退只提示一次，避免长扫描中每页重复刷屏。
static LEGACY_ABOGUS_FALLBACK_WARNED: AtomicBool = AtomicBool::new(false);

// ---------- 抖音 secsdk 现场签名（Node 子进程） ----------
// 我的喜欢/收藏夹等接口由抖音 Turing 安全网关校验 secsdk（x-secsdk-web-signature）。
// 这里把签名器与 SDK 内嵌进二进制，首次使用时释放到 CONFIG_DIR/tools/douyin/，
// 再用 Node 子进程现场签名。

/// 内嵌的抖音签名器（生成 timestamp + x-secsdk-web-signature）。
const DOUYIN_SIGNER_JS: &str = include_str!("../../../scripts/douyin-signer.cjs");
const DOUYIN_SDK_SECSDK_RUNTIME_JS: &str = include_str!("../../../scripts/douyin-sdk/secsdk-runtime.js");
const DOUYIN_SDK_WEBSIGN_ENV_JS: &str = include_str!("../../../scripts/douyin-sdk/websign-env.js");

/// 抖音签名器落盘目录（CONFIG_DIR/tools/douyin/）。
fn douyin_signer_tools_dir() -> PathBuf {
    CONFIG_DIR.join("tools").join("douyin")
}

/// 确保签名器与 SDK 已写入磁盘（缺失或长度不符时重新释放）。
async fn ensure_douyin_signer() -> Result<PathBuf> {
    let dir = douyin_signer_tools_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .context("创建抖音签名器目录失败")?;
    let files: &[(&str, &str)] = &[
        ("douyin-signer.cjs", DOUYIN_SIGNER_JS),
        ("secsdk-runtime.js", DOUYIN_SDK_SECSDK_RUNTIME_JS),
        ("websign-env.js", DOUYIN_SDK_WEBSIGN_ENV_JS),
    ];
    let mut signer_path = None;
    for (name, content) in files {
        let path = if *name == "douyin-signer.cjs" {
            let p = dir.join(name);
            signer_path = Some(p.clone());
            p
        } else {
            dir.join("douyin-sdk").join(name)
        };
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .context("创建抖音签名器子目录失败")?;
        }
        let needs_write = match tokio::fs::metadata(&path).await {
            Ok(meta) => meta.len() != content.len() as u64,
            Err(_) => true,
        };
        if needs_write {
            tokio::fs::write(&path, content)
                .await
                .with_context(|| format!("写入抖音签名器文件 {name} 失败"))?;
        }
    }
    Ok(signer_path.expect("签名器路径必填"))
}

/// 查找 Node.js 运行时：优先 BILI_SYNC_DOUYIN_NODE / BILI_SYNC_TIKTOK_NODE，
/// 其次常见安装路径与 CONFIG_DIR/tools，最后系统 PATH。
fn find_douyin_node() -> Option<PathBuf> {
    for var in ["BILI_SYNC_DOUYIN_NODE", "BILI_SYNC_TIKTOK_NODE"] {
        if let Ok(configured) = std::env::var(var) {
            let path = PathBuf::from(configured);
            let node_name = if cfg!(windows) { "node.exe" } else { "node" };
            if path.is_file() {
                return Some(path);
            }
            let candidate = if path.is_dir() { path.join(node_name) } else { path };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    #[cfg(windows)]
    {
        let candidates = [
            PathBuf::from(r"C:\Program Files\nodejs\node.exe"),
            PathBuf::from(r"C:\Program Files (x86)\nodejs\node.exe"),
            CONFIG_DIR.join("bin").join("node.exe"),
            CONFIG_DIR.join("tools").join("node.exe"),
        ];
        if let Some(path) = candidates.into_iter().find(|path| path.is_file()) {
            return Some(path);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        let node_name = if cfg!(windows) { "node.exe" } else { "node" };
        std::env::split_paths(&paths)
            .map(|dir| dir.join(node_name))
            .find(|path| path.is_file())
    })
}

/// 用官方 secsdk 现场签名抖音受保护接口 URL，返回签名后的完整 URL。
///
/// 需要 Node.js 与已导入的 douyin-cookies.txt、douyin-secsdk.json
/// （后者由“外部平台登录助手”在电脑浏览器同步 TikTok/抖音登录状态时导出，
/// 包含 secsdk 会话密钥）。签名失败时给出明确指引而不是静默 403。
async fn sign_douyin_url(url: &str) -> Result<String> {
    let signer = ensure_douyin_signer().await?;
    let node = find_douyin_node().ok_or_else(|| {
        anyhow!(
            "未找到 Node.js 运行时：抖音收藏夹/我的喜欢接口需要 Node.js 执行官方 webmssdk+secsdk 现场签名。请安装 Node.js，或通过环境变量 BILI_SYNC_DOUYIN_NODE 指定 node 路径"
        )
    })?;
    let signer_env_dir = sync_douyin_signer_env().await?;
    let mut command = crate::utils::process::tokio_command(&node);
    command
        .arg(&signer)
        .arg(url)
        .env("BILI_SYNC_CONFIG_DIR", signer_env_dir)
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(60), command.output())
        .await
        .map_err(|_| anyhow!("抖音签名器执行超时（60s）"))?
        .map_err(|error| anyhow!("启动抖音签名器失败（Node 运行时不完整？）：{error}"))?;
    if !output.status.success() {
        bail!(
            "抖音签名器执行失败（退出码 {}）：{}",
            output.status.code().unwrap_or(-1),
            douyin_signer_output_text(&output.stderr, &output.stdout)
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let marker = "__SIGN_RESULT__";
    let signed = stdout
        .rfind(marker)
        .and_then(|index| serde_json::from_str::<serde_json::Value>(stdout[index + marker.len()..].trim()).ok())
        .filter(|value| value.get("ok").and_then(serde_json::Value::as_bool) == Some(true))
        .and_then(|value| {
            value
                .get("signed_url")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        });
    let Some(signed) = signed else {
        bail!(
            "抖音签名器未返回有效签名 URL：{}",
            douyin_signer_output_text(&output.stderr, &output.stdout)
        );
    };
    if !signed.starts_with("https://") {
        bail!("抖音签名器返回的签名 URL 无效");
    }
    Ok(signed)
}

/// 把签名器子进程输出截断为可读文本（UTF-8）。
fn douyin_signer_output_text(stderr: &[u8], stdout: &[u8]) -> String {
    let stderr_text = String::from_utf8_lossy(stderr).to_string();
    let text = if stderr_text.trim().is_empty() {
        String::from_utf8_lossy(stdout).to_string()
    } else {
        stderr_text
    };
    let text = text.trim();
    if text.chars().count() > 300 {
        let tail: String = text
            .chars()
            .rev()
            .take(300)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("…{tail}")
    } else {
        text.to_string()
    }
}

async fn signed_get_impl(
    base_url: &str,
    mut pairs: Vec<(&str, String)>,
    with_webid: bool,
) -> Result<serde_json::Value> {
    // 抓包中的所有受保护 Web API 都会把同一浏览器会话的 webid、verifyFp/fp
    // 和 msToken 一并纳入 a_bogus。关注列表对这些字段相对宽松，但作品详情、
    // 放映厅和短剧接口会严格校验，不能因为登录 Cookie 可用就省略设备参数。
    ensure_search_ms_token(false).await?;
    let cookies = cookie_values();
    if with_webid {
        pairs.push(("webid", stable_webid().await?));
    }
    if let Some(uifid) = cookies.get("UIFID").or_else(|| cookies.get("UIFID_TEMP")) {
        pairs.push(("uifid", uifid.clone()));
    }
    let verify_fp = stable_verify_fp().await?;
    pairs.push(("verifyFp", verify_fp.clone()));
    pairs.push(("fp", verify_fp));
    if let Some(ms_token) = cookies.get("msToken").cloned() {
        pairs.push(("msToken", ms_token));
    }
    // 收藏夹/我的喜欢等受保护接口走官方 SDK 现场签名；其余接口继续用
    // 旧的 f2 移植快速路径。作者作品接口已并入 SDK 签名列表：自 2026-09 起
    // 抖音对作者作品接口的风控校验已收紧，旧 a_bogus 约有半数请求被 Argus
    // 以 HTTP 403 拒绝，官方 secsdk 签名则连续通过；仅当用户只导入了
    // cookies.txt（无 secsdk 会话）时才回退旧算法尽力而为。
    let needs_sdk = endpoint_needs_sdk_signature(base_url);
    let legacy_fallback = endpoint_allows_legacy_abogus_fallback(base_url) && douyin_secsdk_text().is_none();
    let used_sdk_signature = needs_sdk && !legacy_fallback;
    // 旧版纯 Rust a_bogus 签名：既是「只导入了 cookies.txt」时的回退，
    // 也是 SDK 现场签名失败时的兜底（作者作品 / 作品详情接口历史上接受旧签名）。
    let legacy_signed_url = |pairs: &[(&str, String)]| -> Result<reqwest::Url> {
        let params = serde_urlencoded::to_string(pairs)?;
        let signature = douyin_sign::generate(&params);
        let mut url = reqwest::Url::parse_with_params(base_url, pairs)?;
        url.query_pairs_mut().append_pair("a_bogus", &signature);
        Ok(url)
    };
    let url = if used_sdk_signature {
        let unsigned = reqwest::Url::parse_with_params(base_url, &pairs)?;
        match sign_douyin_url(unsigned.as_str()).await {
            Ok(signed) => reqwest::Url::parse(&signed)?,
            // 签名器现场失败（secsdk 会话过期、影子文件异常等）时不直接判死：
            // 回退旧 a_bogus 尽力而为，是否被平台接受由随后的 HTTP 状态决定。
            Err(error) if endpoint_allows_legacy_abogus_fallback(base_url) => {
                warn!(
                    target: "bili_sync_rs::douyin",
                    error = %error,
                    "抖音 SDK 现场签名失败，回退旧版 a_bogus 签名尽力而为（可能被平台风控拒绝）：{error}"
                );
                legacy_signed_url(&pairs)?
            }
            Err(error) => return Err(error),
        }
    } else {
        if legacy_fallback && !LEGACY_ABOGUS_FALLBACK_WARNED.swap(true, AtomicOrdering::Relaxed) {
            warn!(
                target: "bili_sync_rs::douyin",
                "未同步抖音 secsdk 签名会话，作者作品接口回退旧版 a_bogus 签名（可能被平台风控拒绝；建议在设置页用电脑端登录助手完整传输一次登录状态）"
            );
        }
        legacy_signed_url(&pairs)?
    };
    let cookies = cookie_values();
    let uifid = cookies.get("UIFID").or_else(|| cookies.get("UIFID_TEMP"));
    let mut attempt = 0usize;
    loop {
        attempt += 1;
        let mut request = client()?
            .get(url.clone())
            .header(reqwest::header::REFERER, "https://www.douyin.com/");
        if let Some(uifid) = uifid {
            request = request.header("uifid", uifid);
        }
        let response = request.send().await.context("请求抖音 Web API 失败")?;
        capture_douyin_response_cookies(&response).await;
        let status = response.status();
        let bytes = response.bytes().await?;
        if status.is_success() {
            if bytes.is_empty() {
                if used_sdk_signature {
                    // 签名已通过但返回空 body：通常是当前出口 IP 被抖音风控
                    // （响应头 bd-ticket-guard-result=1101 + bdturing 滑块验证）。
                    // 更换外源代理节点或刷新 cookies 后通常可恢复。
                    bail!("{} 返回空响应：签名已通过但未返回数据，通常是登录 Cookie 不完整/已失效，或当前出口 IP 被抖音风控。请用「外部平台登录助手」重新同步抖音登录状态（Cookie + secsdk 签名会话），或更换外源代理节点后重试", endpoint_display_name(base_url));
                } else {
                    bail!("抖音 Web API 返回空响应；请重新导入电脑浏览器刚导出的抖音 Cookie");
                }
            }
            return serde_json::from_slice(&bytes).context("解析抖音 Web API 响应失败");
        }
        let risk_limited = status == reqwest::StatusCode::FORBIDDEN
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS
            || status.is_server_error();
        if risk_limited {
            // 风控事件写入全局状态，随后的翻页/弹幕/源扫描重试都会放慢节奏。
            record_douyin_risk_event().await;
        }
        if !risk_limited || attempt >= RISK_RETRY_ATTEMPTS {
            bail!("抖音 Web API 返回 HTTP {status}");
        }
        let wait = Duration::from_secs(3u64 * attempt as u64);
        warn!(
            target: "bili_sync_rs::douyin",
            status = %status,
            attempt,
            wait_secs = wait.as_secs(),
            "抖音 Web API 触发风控或限流，延迟后重试"
        );
        tokio::time::sleep(wait).await;
    }
}

async fn browser_get_with_referer(
    base_url: &str,
    pairs: Vec<(&str, String)>,
    referer: &str,
) -> Result<serde_json::Value> {
    let url = reqwest::Url::parse_with_params(base_url, &pairs)?;
    // 搜索请求使用与查询参数一致的 Chrome UA，但继续复用项目原有 HTTP
    // 客户端栈；不内置 Chromium，也不额外增加 Docker 运行进程或镜像依赖。
    let mut request = reqwest::Client::builder()
        .user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
             (KHTML, like Gecko) Chrome/149.0.0.0 Safari/537.36",
        )
        .timeout(REQUEST_TIMEOUT)
        .build()?
        .get(url.as_str())
        .header(reqwest::header::COOKIE.as_str(), cookie_header()?)
        .header(reqwest::header::ACCEPT, "application/json, text/plain, */*")
        .header(reqwest::header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,en;q=0.8")
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .header(reqwest::header::PRAGMA, "no-cache")
        .header(
            "sec-ch-ua",
            r#""Not;A=Brand";v="8", "Chromium";v="149", "Google Chrome";v="149""#,
        )
        .header("sec-ch-ua-mobile", "?0")
        .header("sec-ch-ua-platform", r#""Windows""#)
        .header("sec-fetch-dest", "empty")
        .header("sec-fetch-mode", "cors")
        .header("sec-fetch-site", "same-origin")
        .header(reqwest::header::REFERER, referer);
    let cookies = cookie_values();
    if let Some(uifid) = cookies.get("UIFID").or_else(|| cookies.get("UIFID_TEMP")) {
        request = request.header("uifid", uifid);
    }
    let response = request.send().await.context("请求抖音 Web API 失败")?;
    capture_douyin_response_cookies(&response).await;
    let status = response.status();
    let bytes = response.bytes().await?;
    if !status.is_success() {
        bail!("抖音 Web API 返回 HTTP {status}");
    }
    if bytes.is_empty() {
        bail!("抖音 Web API 返回空响应；请重新导入电脑浏览器刚导出的抖音 Cookie");
    }
    serde_json::from_slice(&bytes).context("解析抖音 Web API 响应失败")
}

async fn generate_webid() -> Result<String> {
    let response = reqwest::Client::builder()
        .user_agent(douyin_sign::user_agent())
        .timeout(REQUEST_TIMEOUT)
        .build()?
        .post("https://mcs.zijieapi.com/webid?aid=6383&sdk_version=5.1.18_zip&device_platform=web")
        .header(reqwest::header::REFERER, "https://www.douyin.com/")
        .json(&serde_json::json!({
            "app_id": 6383,
            "referer": "https://www.douyin.com/",
            "url": "https://www.douyin.com/",
            "user_agent": douyin_sign::user_agent(),
            "user_unique_id": ""
        }))
        .send()
        .await
        .context("获取抖音搜索 webid 失败")?;
    if !response.status().is_success() {
        bail!("获取抖音搜索 webid 返回 HTTP {}", response.status());
    }
    response
        .json::<serde_json::Value>()
        .await?
        .get("web_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .context("抖音 webid 响应缺少 web_id")
}

/// webid 是抖音网页的设备标识，不是一次性请求参数。浏览器会长期复用同一个
/// user_unique_id；每次搜索都重新生成会被识别为同一会话在不断更换设备，几次
/// 请求后即返回 verify_check。因此首次生成后与 Cookie 一样落到配置目录复用。
async fn stable_webid() -> Result<String> {
    if let Some(value) = douyin_single_value(crate::credential_store::keys::DOUYIN_WEBID) {
        if valid_webid(&value) {
            return Ok(value);
        }
    }
    let webid = generate_webid().await?;
    set_douyin_single_value(crate::credential_store::keys::DOUYIN_WEBID, &webid).await?;
    Ok(webid)
}

fn valid_webid(value: &str) -> bool {
    (15..=24).contains(&value.len()) && value.chars().all(|character| character.is_ascii_digit())
}

fn valid_verify_fp(value: &str) -> bool {
    value.len() == 52
        && value.starts_with("verify_")
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn base36(mut value: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".to_string();
    }
    let mut output = Vec::new();
    while value > 0 {
        output.push(DIGITS[(value % 36) as usize]);
        value /= 36;
    }
    output.reverse();
    String::from_utf8(output).unwrap_or_default()
}

fn generate_verify_fp() -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut random = rand::thread_rng();
    let mut suffix = [0u8; 36];
    for (index, byte) in suffix.iter_mut().enumerate() {
        *byte = match index {
            8 | 13 | 18 | 23 => b'_',
            14 => b'4',
            19 => ALPHABET[(random.gen_range(0..ALPHABET.len()) & 3) | 8],
            _ => ALPHABET[random.gen_range(0..ALPHABET.len())],
        };
    }
    format!("verify_{}_{}", base36(timestamp), String::from_utf8_lossy(&suffix))
}

/// verifyFp/fp 与 webid 一样属于浏览器会话指纹。每次搜索重新生成会导致同一
/// Cookie 在短时间内不断更换设备指纹，因此首次生成后持久化复用。
async fn stable_verify_fp() -> Result<String> {
    if let Some(value) = douyin_single_value(crate::credential_store::keys::DOUYIN_VERIFY_FP) {
        if valid_verify_fp(&value) {
            return Ok(value);
        }
    }
    let value = generate_verify_fp();
    set_douyin_single_value(crate::credential_store::keys::DOUYIN_VERIFY_FP, &value).await?;
    Ok(value)
}

fn valid_ms_token(value: &str) -> bool {
    matches!(value.trim().len(), 164 | 184)
}

fn imported_cookie_has_ms_token() -> bool {
    read_cookie_file_values()
        .get("msToken")
        .is_some_and(|value| valid_ms_token(value))
}

async fn ensure_search_ms_token(force_refresh: bool) -> Result<()> {
    if imported_cookie_has_ms_token() {
        return Ok(());
    }
    if !force_refresh {
        if let Some(value) = douyin_single_value(crate::credential_store::keys::DOUYIN_MSTOKEN) {
            if valid_ms_token(&value) {
                // 保留原文件时代 12 小时内复用的新鲜度语义：
                // 数据库的 updated_at 代替文件 mtime。
                if let Some(updated_at_unix) =
                    crate::credential_store::updated_at(crate::credential_store::keys::DOUYIN_MSTOKEN)
                {
                    if chrono::Utc::now().timestamp().saturating_sub(updated_at_unix) < 12 * 3600 {
                        return Ok(());
                    }
                } else {
                    return Ok(());
                }
            }
        }
    }

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let response = reqwest::Client::builder()
        .user_agent(douyin_sign::user_agent())
        .timeout(REQUEST_TIMEOUT)
        .build()?
        .post(DOUYIN_MSTOKEN_API)
        .header(reqwest::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .json(&serde_json::json!({
            "magic": 538969122u64,
            "version": 1,
            "dataType": 8,
            "strData": DOUYIN_MSTOKEN_STR_DATA.trim(),
            "ulr": 0,
            "tspFromClient": timestamp
        }))
        .send()
        .await
        .context("生成抖音搜索 msToken 失败")?;
    if !response.status().is_success() {
        bail!("生成抖音搜索 msToken 返回 HTTP {}", response.status());
    }
    let token = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|part| part.trim().strip_prefix("msToken=").map(str::to_string))
        .filter(|value| valid_ms_token(value))
        .context("抖音 mssdk 响应没有返回有效 msToken")?;
    set_douyin_single_value(crate::credential_store::keys::DOUYIN_MSTOKEN, &token).await?;
    Ok(())
}

fn client() -> Result<reqwest::Client> {
    let cookie = cookie_header()?;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::COOKIE,
        reqwest::header::HeaderValue::from_str(&cookie).context("抖音 Cookie 包含无效字符")?,
    );
    Ok(reqwest::Client::builder()
        .default_headers(headers)
        .user_agent(douyin_sign::user_agent())
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()?)
}

/// 已导入抖音登录凭证时返回 Cookie 请求头，未导入返回 None。
/// 供「匿名优先、登录兜底」的接口（如移动端收藏夹作品）使用。
fn optional_cookie_header() -> Option<String> {
    let values = cookie_values();
    (!values.is_empty()).then(|| {
        values
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

pub(crate) fn cookie_header() -> Result<String> {
    let values = cookie_values();
    if values.is_empty() {
        bail!("尚未导入抖音登录凭证");
    }
    Ok(values
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("; "))
}

fn read_cookie_file_values() -> HashMap<String, String> {
    douyin_cookie_text()
        .map(|contents| {
            contents
                .lines()
                .filter_map(|line| {
                    let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
                    if line.trim_start().starts_with('#') {
                        return None;
                    }
                    let columns = line.split('\t').collect::<Vec<_>>();
                    (columns.len() >= 7 && is_douyin_cookie_domain(columns[0]))
                        .then(|| (columns[5].to_string(), columns[6].to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cookie_values() -> HashMap<String, String> {
    let mut values = read_cookie_file_values();
    if !values.contains_key("msToken") {
        if let Some(token) = douyin_single_value(crate::credential_store::keys::DOUYIN_MSTOKEN) {
            if valid_ms_token(&token) {
                values.insert("msToken".to_string(), token);
            }
        }
    }
    values
}

pub(crate) fn append_cookies(command: &mut tokio::process::Command) {
    if let Some(path) = douyin_cookie_file() {
        command.arg("--cookies").arg(path);
    }
}

pub(crate) fn cookie_path() -> PathBuf {
    CONFIG_DIR.join("douyin-cookies.txt")
}

/// 抖音 secsdk 会话密钥文件（由外部平台登录助手同步的 localStorage 写入）。
pub(crate) fn douyin_secsdk_path() -> PathBuf {
    CONFIG_DIR.join("douyin-secsdk.json")
}

/// 抖音 cookies 当前内容：优先数据库，回退旧版 cookies.txt（启动迁移会搬进数据库）。
fn douyin_cookie_text() -> Option<String> {
    if let Some(value) = crate::credential_store::get(crate::credential_store::keys::DOUYIN_COOKIES) {
        return Some(value);
    }
    std::fs::read_to_string(cookie_path()).ok()
}

/// 抖音 secsdk 签名会话 JSON 当前内容：优先数据库，回退旧版 douyin-secsdk.json。
fn douyin_secsdk_text() -> Option<String> {
    if let Some(value) = crate::credential_store::get(crate::credential_store::keys::DOUYIN_SECSDK) {
        return Some(value);
    }
    std::fs::read_to_string(douyin_secsdk_path()).ok()
}

async fn set_douyin_cookies(contents: &str) -> Result<()> {
    crate::credential_store::set(crate::credential_store::keys::DOUYIN_COOKIES, contents).await
}

async fn set_douyin_secsdk(json: &str) -> Result<()> {
    crate::credential_store::set(crate::credential_store::keys::DOUYIN_SECSDK, json).await
}

/// 抖音是否已导入可用会话（cookies 有效）。
fn douyin_has_session() -> bool {
    douyin_cookie_text().is_some_and(|contents| is_netscape_douyin_cookie_file(&contents))
}

/// 从 Netscape cookies.txt 文本里解析抖音登录会话 Cookie 的过期时间；
/// 会话 Cookie 已过期时返回一句可直接给用户看的中文提示，否则返回 `None`。
fn douyin_login_expiry_hint_from_jar(jar: &str) -> Option<String> {
    const SESSION_COOKIE_NAMES: [&str; 3] = ["sessionid", "sessionid_ss", "sid_tt"];
    let mut earliest_expiry: Option<i64> = None;
    for line in jar.lines() {
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.trim_start().starts_with('#') {
            continue;
        }
        let columns = line.split('\t').collect::<Vec<_>>();
        if columns.len() < 7 || !is_douyin_cookie_domain(columns[0]) {
            continue;
        }
        if !SESSION_COOKIE_NAMES.contains(&columns[5]) {
            continue;
        }
        let Ok(expiry) = columns[4].trim().parse::<i64>() else {
            continue;
        };
        // 过期时间为 0 的是浏览器会话 Cookie（关闭浏览器即失效），没有可判断的时间戳。
        if expiry <= 0 {
            continue;
        }
        earliest_expiry = Some(earliest_expiry.map_or(expiry, |current| current.min(expiry)));
    }
    let expiry = earliest_expiry?;
    if chrono::Utc::now().timestamp() <= expiry {
        return None;
    }
    let expired_at = chrono::DateTime::from_timestamp(expiry, 0)?
        .format("%Y-%m-%d")
        .to_string();
    Some(format!("抖音登录凭证已于 {expired_at} 过期，请重新导入抖音 Cookie"))
}

/// 读取当前抖音 Cookie，判断登录会话是否已过期。
fn douyin_login_expiry_hint() -> Option<String> {
    douyin_cookie_text()
        .as_deref()
        .and_then(douyin_login_expiry_hint_from_jar)
}

/// 返回可传给 yt-dlp `--cookies` 的抖音 cookie 文件路径（数据库影子文件或旧版文件）。
fn douyin_cookie_file() -> Option<PathBuf> {
    let contents = douyin_cookie_text()?;
    if contents.trim().is_empty() {
        return None;
    }
    match crate::credential_store::sync_shadow(crate::credential_store::keys::DOUYIN_COOKIES, &contents) {
        Ok(path) => Some(path),
        Err(error) => {
            warn!(target: "bili_sync_rs::douyin", error = %error, "写入抖音影子 Cookie 文件失败");
            None
        }
    }
}

/// 抖音 Node 签名器使用的影子环境目录（含 douyin-cookies.txt + douyin-secsdk.json）。
fn douyin_signer_shadow_dir() -> PathBuf {
    std::env::temp_dir().join("bili-sync-external").join("douyin-signer")
}

/// 签名器会话文件的写入锁。
///
/// 多个下载任务会并发请求签名，若不加锁，A 任务正在重写 douyin-secsdk.json、
/// B 任务的 Node 子进程恰好读该文件，就会读到半截 JSON 并报出
/// 「缺少抖音 secsdk 签名会话（含 s_sdk_crypt_sdk / s_sdk_server_cert_key）」——
/// 明明凭证是好的，却偶发签名失败。这里串行化写入，并只在内容变化时重写。
static DOUYIN_SIGNER_ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 把数据库里的 cookies 与 secsdk 会话写入签名器影子目录，返回该目录。
async fn sync_douyin_signer_env() -> Result<PathBuf> {
    let _guard = DOUYIN_SIGNER_ENV_LOCK.lock().await;
    let dir = douyin_signer_shadow_dir();
    tokio::fs::create_dir_all(&dir).await?;
    let cookies = douyin_cookie_text().context("缺少抖音 cookies：请先在设置页导入 cookies.txt")?;
    let secsdk = douyin_secsdk_text().context("缺少抖音 secsdk 签名会话：请用电脑端登录助手重新传输登录状态")?;
    write_signer_env_file(&dir.join("douyin-cookies.txt"), cookies.as_bytes()).await?;
    write_signer_env_file(&dir.join("douyin-secsdk.json"), secsdk.as_bytes()).await?;
    Ok(dir)
}

/// 内容一致时跳过写入；需要写入时先落临时文件再原子替换，
/// 保证并发启动的 Node 签名器进程永远读到完整文件。
async fn write_signer_env_file(path: &Path, contents: &[u8]) -> Result<()> {
    if let Ok(existing) = tokio::fs::read(path).await {
        if existing == contents {
            return Ok(());
        }
    }
    let temporary = path.with_extension("writing");
    tokio::fs::write(&temporary, contents).await?;
    tokio::fs::rename(&temporary, path).await?;
    Ok(())
}

/// webid / verify_fp / msToken 等单值凭证的数据库读取。
fn douyin_single_value(key: &str) -> Option<String> {
    crate::credential_store::get(key)
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

async fn set_douyin_single_value(key: &str, value: &str) -> Result<()> {
    crate::credential_store::set(key, value.trim()).await
}

/// 抖音登录状态相关文件（主 Cookie 与设备参数）的基准名。
const DOUYIN_LOGIN_STATE_BASES: [&str; 4] = [
    "douyin-cookies.txt",
    "douyin-mstoken.txt",
    "douyin-verify-fp.txt",
    "douyin-webid.txt",
];

/// 清理旧版或历史导入残留的抖音登录状态文件。
///
/// 旧版本升级后可能残留旧会话的 cookies.txt、msToken、verify_fp、webid 以及
/// `*.backup` / `*.importing` / `*.before-har-*` 等备份快照；新旧混用会导致
/// 签名校验或风控异常。新导入前调用，先清干净再写入新会话。
pub(crate) async fn clear_douyin_login_state() {
    for key in [
        crate::credential_store::keys::DOUYIN_COOKIES,
        crate::credential_store::keys::DOUYIN_SECSDK,
        crate::credential_store::keys::DOUYIN_MSTOKEN,
        crate::credential_store::keys::DOUYIN_WEBID,
        crate::credential_store::keys::DOUYIN_VERIFY_FP,
    ] {
        if crate::credential_store::has(key) {
            if let Err(error) = crate::credential_store::delete(key).await {
                warn!(target: "bili_sync_rs::douyin", error = %error, "清理数据库中的抖音登录凭证失败");
            }
        }
    }
    clear_douyin_login_state_except(None).await;
}

async fn clear_douyin_login_state_except(exclude: Option<&Path>) {
    let mut removed = 0usize;
    let Ok(mut entries) = tokio::fs::read_dir(&*CONFIG_DIR).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if !entry.file_type().await.map(|kind| kind.is_file()).unwrap_or(false) {
            continue;
        }
        if exclude.is_some_and(|excluded| entry.path() == excluded) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_login_state = DOUYIN_LOGIN_STATE_BASES
            .iter()
            .any(|base| name == *base || name.starts_with(&format!("{base}.")));
        if !is_login_state {
            continue;
        }
        match tokio::fs::remove_file(entry.path()).await {
            Ok(()) => removed += 1,
            Err(error) => warn!(path = %entry.path().display(), error = %error, "清理旧抖音登录状态文件失败"),
        }
    }
    if removed > 0 {
        info!(target: "bili_sync_rs::douyin", removed, "已清理旧版抖音登录状态文件，重新导入新会话");
    }
}

/// 浏览器式被动续约：把抖音响应里的 `Set-Cookie` 合并写回 cookies.txt。
///
/// 抖音服务端会在正常响应中轮换/续期 `ttwid`、`passport_csrf_token` 等会话
/// Cookie；合并回本地文件后，工具会像浏览器一样持续续约，而不是等到会话过期
/// 才提示重新导入。写入做了 30 秒节流，避免并发请求互相覆盖。
static LAST_DOUYIN_COOKIE_RENEW_MS: AtomicU64 = AtomicU64::new(0);

async fn capture_douyin_response_cookies(response: &reqwest::Response) {
    if response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .next()
        .is_none()
    {
        return;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0);
    if now_ms.saturating_sub(LAST_DOUYIN_COOKIE_RENEW_MS.load(AtomicOrdering::Relaxed)) < 30_000 {
        return;
    }
    LAST_DOUYIN_COOKIE_RENEW_MS.store(now_ms, AtomicOrdering::Relaxed);
    let fallback_domain = response.url().host_str().unwrap_or("www.douyin.com").to_string();
    if let Some(contents) = douyin_cookie_text() {
        if let Some(merged) = crate::utils::netscape_cookies::renew_cookie_text(
            &contents,
            response.headers(),
            &fallback_domain,
            is_douyin_cookie_domain,
        ) {
            if let Err(error) = set_douyin_cookies(&merged).await {
                warn!(target: "bili_sync_rs::douyin", error = %error, "写回抖音续约后的 Cookie 失败");
            }
        }
    }
}

/// 登录状态探测结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DouyinLoginProbe {
    /// 会话有效，且已顺带完成一次被动续约。
    Valid,
    /// 明确未登录/已失效（响应正常但缺少账号资料），守护任务应清理并提示。
    Expired,
    /// 网络错误或风控（403/限流），无法判断，保留现有会话不做清理。
    Unclear,
    /// 尚未导入过登录状态，守护任务不做处理也不提示。
    NotConfigured,
}

/// 探测抖音登录状态：请求当前账号资料接口。
///
/// 仅在响应明确表示未登录时返回 `Expired`；HTTP 403 等风控或网络错误一律返回
/// `Unclear`，避免把“被风控”误判成“掉登录”而清掉用户会话。
pub(crate) async fn probe_douyin_login() -> DouyinLoginProbe {
    if !douyin_has_session() {
        return DouyinLoginProbe::NotConfigured;
    }
    match signed_get(DOUYIN_PROFILE_SELF_API, common_query_pairs()).await {
        Ok(value) => {
            let logged_in = value
                .get("user")
                .and_then(serde_json::Value::as_object)
                .and_then(|user| user.get("uid"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|uid| !uid.trim().is_empty());
            if logged_in {
                DouyinLoginProbe::Valid
            } else {
                DouyinLoginProbe::Expired
            }
        }
        Err(error) => {
            let text = format!("{:#}", error);
            if text.contains("Cookie 已失效") || text.contains("请重新导入") {
                DouyinLoginProbe::Expired
            } else {
                DouyinLoginProbe::Unclear
            }
        }
    }
}

fn ensure_session() -> Result<()> {
    if douyin_has_session() {
        Ok(())
    } else {
        bail!("抖音作者作品接口需要新鲜 Cookie，请在设置页重新导入登录凭证（电脑端登录助手或 cookies.txt）")
    }
}

/// 抖音「已登录」相关的会话 Cookie 名。
///
/// 游客访问 douyin.com 只会拿到 ttwid / UIFID / fpk1 / __ac_signature 这类设备与风控
/// Cookie，不会出现下面这些字段；而作者作品、收藏夹、我的喜欢等接口都要求登录会话。
const DOUYIN_LOGIN_COOKIE_NAMES: [&str; 6] = [
    "sessionid",
    "sessionid_ss",
    "sid_tt",
    "uid_tt",
    "uid_tt_ss",
    "sid_guard",
];

/// 从 Netscape cookies.txt 里找出第一条登录会话 Cookie 名；游客 Cookie 返回 `None`。
fn douyin_login_cookie_name(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.trim_start().starts_with('#') {
            return None;
        }
        let columns = line.split('\t').collect::<Vec<_>>();
        if columns.len() < 7 || !is_douyin_cookie_domain(columns[0]) {
            return None;
        }
        let name = columns[5].trim();
        DOUYIN_LOGIN_COOKIE_NAMES
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(name))
            .then(|| name.to_string())
    })
}

/// 导入抖音凭证前的旧会话快照，用于自检失败时回滚。
///
/// `import_douyin_cookie_file` 会先清理旧凭证再写入新凭证，如果新凭证其实是
/// 「游客 Cookie」，清理动作就把原本可用的会话弄丢了。这里在清理前抓一份快照，
/// 自检判定未登录时写回去。
struct DouyinCredentialSnapshot {
    values: Vec<(&'static str, Option<String>)>,
}

impl DouyinCredentialSnapshot {
    fn capture() -> Self {
        Self {
            values: [
                crate::credential_store::keys::DOUYIN_COOKIES,
                crate::credential_store::keys::DOUYIN_SECSDK,
                crate::credential_store::keys::DOUYIN_MSTOKEN,
                crate::credential_store::keys::DOUYIN_WEBID,
                crate::credential_store::keys::DOUYIN_VERIFY_FP,
            ]
            .into_iter()
            .map(|key| (key, crate::credential_store::get(key)))
            .collect(),
        }
    }

    async fn restore(self) {
        for (key, value) in self.values {
            let result = match value {
                Some(value) => crate::credential_store::set(key, &value).await,
                None if crate::credential_store::has(key) => crate::credential_store::delete(key).await,
                None => Ok(()),
            };
            if let Err(error) = result {
                warn!(target: "bili_sync_rs::douyin", key, error = %error, "回滚抖音登录凭证失败");
            }
        }
        info!(target: "bili_sync_rs::douyin", "已回滚到导入前的抖音登录凭证");
    }
}

/// 导入后的登录态自检结论。
enum DouyinImportVerification {
    /// 确认已登录，附带 uid 与昵称。
    LoggedIn { uid: String, nickname: String },
    /// 平台明确表示未登录（响应正常但没有登录用户）。
    NotLoggedIn(String),
    /// 风控/网络/签名器异常，无法判断登录态，不应据此回滚。
    Unconfirmed(String),
}

/// 用刚写入的凭证请求「当前登录用户资料」，确认拿到的确实是登录态。
///
/// 只检查 Cookie 字段名可能被「有 sessionid 但已失效」的情况骗过，所以这里做一次
/// 端到端确认：`user.uid` 非空才算登录成功。风控与网络错误一律归为
/// `Unconfirmed`，避免把可用会话误判成未登录而回滚。
async fn verify_douyin_import() -> DouyinImportVerification {
    match signed_get(DOUYIN_PROFILE_SELF_API, common_query_pairs()).await {
        Ok(value) => {
            let user = value.get("user").filter(|user| user.is_object());
            let uid = user
                .and_then(|user| user.get("uid"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if !uid.is_empty() {
                let nickname = user
                    .and_then(|user| user.get("nickname"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                return DouyinImportVerification::LoggedIn { uid, nickname };
            }
            let detail =
                text(&value, &["status_msg", "message"]).unwrap_or_else(|| "抖音未返回登录用户资料".to_string());
            DouyinImportVerification::NotLoggedIn(detail)
        }
        Err(error) => {
            let detail = format!("{error:#}");
            // 签名器缺失/风控/网络类失败都不能证明「未登录」。
            let unconfirmed = [
                "secsdk",
                "签名",
                "HTTP 403",
                "HTTP 429",
                "空响应",
                "timed out",
                "超时",
                "请求抖音",
            ]
            .iter()
            .any(|needle| detail.contains(needle));
            if unconfirmed {
                DouyinImportVerification::Unconfirmed(detail)
            } else {
                DouyinImportVerification::NotLoggedIn(detail)
            }
        }
    }
}

fn is_netscape_douyin_cookie_file(contents: &str) -> bool {
    let has_header = contents
        .lines()
        .take(4)
        .any(|line| line.contains("HTTP Cookie File") || line.contains("Netscape"));
    has_header
        && contents.lines().any(|line| {
            let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
            if line.trim_start().starts_with('#') {
                return false;
            }
            let columns = line.split('\t').collect::<Vec<_>>();
            columns.len() >= 7
                && is_douyin_cookie_domain(columns[0])
                && matches!(
                    columns[5],
                    "ttwid" | "msToken" | "passport_csrf_token" | "sessionid" | "sid_guard"
                )
        })
}

async fn validate_cookie_contents(contents: &str) -> Result<()> {
    if !is_netscape_douyin_cookie_file(contents) {
        bail!("Cookie 文件没有可用的 douyin.com 会话字段");
    }
    let response = reqwest::Client::builder()
        .user_agent(douyin_sign::user_agent())
        .timeout(REQUEST_TIMEOUT)
        .build()?
        .get("https://www.douyin.com/")
        .header(
            reqwest::header::COOKIE,
            contents
                .lines()
                .filter_map(|line| {
                    let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
                    if line.trim_start().starts_with('#') {
                        return None;
                    }
                    let columns = line.split('\t').collect::<Vec<_>>();
                    (columns.len() >= 7 && is_douyin_cookie_domain(columns[0]))
                        .then(|| format!("{}={}", columns[5], columns[6]))
                })
                .collect::<Vec<_>>()
                .join("; "),
        )
        .send()
        .await?;
    if !response.status().is_success() {
        bail!("抖音首页验证返回 HTTP {}", response.status());
    }
    Ok(())
}

fn is_douyin_cookie_domain(domain: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    domain == "douyin.com"
        || domain.ends_with(".douyin.com")
        || domain == "bytedance.com"
        || domain.ends_with(".bytedance.com")
}

fn image_url(value: Option<&serde_json::Value>) -> Option<String> {
    value
        .and_then(|value| value.get("url_list").and_then(serde_json::Value::as_array))
        .and_then(|items| items.first())
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .or_else(|| value.and_then(serde_json::Value::as_str).map(str::to_string))
}

/// 从抖音作品、短剧或放映厅链接中提取作品 ID。
pub(crate) fn aweme_id(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next()?;
    let id = path.trim_end_matches('/').rsplit('/').next()?;
    (!id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit())).then_some(id)
}

/// 解析抖音媒体元数据。原生详情接口优先，yt-dlp 仅作为普通作品的兜底解析器。
pub(crate) async fn extract_metadata(
    aweme_id: &str,
    source: Option<&youtube_source::Model>,
    control_aweme_id: Option<&str>,
) -> Result<ExternalMediaMetadata> {
    match extract_metadata_native(aweme_id, source, control_aweme_id).await {
        Ok(metadata) => Ok(metadata),
        Err(native_error) => {
            let native_text = format!("{:#}", native_error);
            if native_text.contains("CENC 加密 DASH") {
                return Err(native_error);
            }
            // 已删除/疑似风控已经被定性，yt-dlp 回退不可能改变结论，只会多一条 WARN
            // 和一次多余的请求（风控期再加一次请求只会让风控更重）。
            if should_skip_douyin_ytdlp_fallback(&native_text) {
                return Err(native_error);
            }
            warn!(
                target: "bili_sync_rs::douyin",
                aweme_id,
                error = %native_text,
                "抖音原生详情接口失败，改用 yt-dlp 解析媒体直链"
            );
            let url = format!("https://www.douyin.com/video/{aweme_id}");
            crate::youtube::extract_ytdlp_metadata(&url, "抖音")
                .await
                .with_context(|| format!("抖音原生详情接口失败：{native_error:#}；yt-dlp 回退也失败"))
        }
    }
}

async fn extract_metadata_native(
    aweme_id: &str,
    source: Option<&youtube_source::Model>,
    control_aweme_id: Option<&str>,
) -> Result<ExternalMediaMetadata> {
    let prefer_original = douyin_original_preference(source);
    let detail = if let Some(source) = source.filter(|source| source.source_type.starts_with("douyin")) {
        fetch_aweme_detail_for_source(&source.source_type, &source.url, aweme_id, control_aweme_id).await?
    } else {
        fetch_aweme_detail(aweme_id).await?
    };
    let slides = detail
        .get("images")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(image_slide)
        .collect::<Vec<_>>();
    // 图集的每一段都可能是图片或视频片段（live photo / 视频混排）。
    // `images` 只统计真正的图片段（视频段的封面属于该段视频，不算原图），
    // 视频段由 `slides` 单独表达，判空时用 `is_slideshow()`。
    let images = slides
        .iter()
        .filter(|slide| !slide.is_video() && !slide.image_urls.is_empty())
        .map(|slide| slide.image_urls.clone())
        .collect::<Vec<_>>();
    let video = detail.get("video");
    let mut formats = video
        .and_then(|video| video.get("bit_rate"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(native_format)
        .collect::<Vec<_>>();
    // 「日常」作品的 `video_model` 可能是空字符串或非法 JSON。这里先把错误暂存，
    // 继续尝试 `play_addr` 回退；只有回退也拿不到格式时才把原始错误抛出去，
    // 保证真正的「CENC 加密 DASH」等错误不会被吞掉。
    let mut video_model_error: Option<anyhow::Error> = None;
    if formats.is_empty() && slides.is_empty() {
        if let Some(video) = video {
            video_model_error = resolve_video_model_formats(video, &mut formats);
            if let Some(error) = &video_model_error {
                debug!(
                    target: "bili_sync_rs::douyin",
                    aweme_id,
                    error = %error,
                    "抖音作品 video_model 为空或无法解析，回落到播放地址"
                );
            }
        }
    }
    if formats.is_empty() && slides.is_empty() {
        if let Some(video) = video {
            push_play_addr_format(video, &mut formats);
        } else if let Some(hint) = douyin_login_expiry_hint() {
            bail!("抖音作品拿不到播放地址：{hint}（这类「日常」作品需要有效的登录状态）");
        } else {
            bail!("抖音作品详情既没有视频流也没有原图");
        }
    }
    if slides.is_empty() {
        if let Some(video) = video {
            if let Some(original) =
                probe_douyin_original_format_candidate_if_enabled(video, &formats, prefer_original).await
            {
                formats.push(original);
            }
        }
    }
    if let Some(video) = video {
        let bit_rate = video
            .get("bit_rate")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        let video_model_present = video
            .get("video_model")
            .or_else(|| video.get("videoModel"))
            .or_else(|| video.get("dynamic_video"))
            .or_else(|| video.get("dynamicVideo"))
            .is_some_and(|value| match value.as_str() {
                Some(raw) => !raw.trim().is_empty(),
                None => !value.is_null(),
            });
        let play_addr_urls = video
            .get("play_addr")
            .and_then(|play_addr| play_addr.get("url_list"))
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        debug!(
            target: "bili_sync_rs::douyin",
            aweme_id,
            bit_rate,
            video_model_present,
            play_addr_urls,
            formats = formats.len(),
            "抖音作品解析结果"
        );
    }
    if formats.is_empty() && slides.is_empty() {
        if let Some(error) = video_model_error {
            return Err(error);
        }
        let detail_keys = detail
            .as_object()
            .map(|object| object.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        let video_keys = video
            .and_then(serde_json::Value::as_object)
            .map(|object| object.keys().cloned().collect::<Vec<_>>().join(","))
            .unwrap_or_default();
        // 字段列表只留在 debug 日志里，避免把一大串内部字段塞进用户可见错误和 DB。
        debug!(
            target: "bili_sync_rs::douyin",
            aweme_id,
            detail_keys = %detail_keys,
            video_keys = %video_keys,
            "抖音作品详情没有可用的原生 MP4 地址"
        );
        if let Some(hint) = douyin_login_expiry_hint() {
            bail!("抖音作品拿不到播放地址：{hint}（这类「日常」作品需要有效的登录状态）");
        }
        bail!("抖音作品详情没有可用的原生 MP4 地址（作品字段：{detail_keys}；视频字段：{video_keys}）");
    }
    let author = detail.get("author");
    let uploader = author.and_then(|value| text(value, &["nickname", "unique_id"]));
    let channel_id = author.and_then(|value| text(value, &["sec_uid", "uid"]));
    // 封面取作品第一段有图的地址（视频段的封面也算），都没有时再退回视频封面。
    let thumbnail = slides
        .iter()
        .find_map(|slide| slide.image_urls.first().cloned())
        .or_else(|| {
            video.and_then(|video| {
                image_url(
                    video
                        .get("cover")
                        .or_else(|| video.get("origin_cover"))
                        .or_else(|| video.get("dynamic_cover")),
                )
            })
        });
    // 横版封面单独留一份：抖音 `cover` 是竖图（媒体库 poster 需要竖版），
    // `dynamic_cover` 才是横图。分开取，fanart/landscape 就不用拿竖图硬拉。
    let fanart = video
        .and_then(|video| video.get("dynamic_cover").or_else(|| video.get("origin_cover")))
        .and_then(|value| image_url(Some(value)));
    let music_urls = urls_from_value(detail.pointer("/music/play_url"));
    let timestamp = detail.get("create_time").and_then(serde_json::Value::as_i64);
    Ok(ExternalMediaMetadata {
        id: detail
            .get("aweme_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(aweme_id)
            .to_string(),
        title: text(&detail, &["desc"]),
        uploader: uploader.clone(),
        uploader_url: channel_id
            .as_deref()
            .map(|id| format!("https://www.douyin.com/user/{id}")),
        channel: uploader,
        channel_id: channel_id.clone(),
        channel_url: channel_id.map(|id| format!("https://www.douyin.com/user/{id}")),
        thumbnail,
        fanart,
        description: text(&detail, &["desc"]),
        language: Some("zh-CN".to_string()),
        upload_date: timestamp
            .and_then(|value| chrono::DateTime::from_timestamp(value, 0).map(|date| date.format("%Y%m%d").to_string())),
        duration: if slides.is_empty() {
            video
                .and_then(|video| video.get("duration"))
                .and_then(serde_json::Value::as_f64)
                .map(|value| value / 1000.0)
        } else {
            // 图集真实时长是各段之和：视频段按原速、图片段固定秒数；
            // 任一段拿不到时长时回退到配乐时长（旧行为）。
            slideshow_duration(&slides)
                .or_else(|| detail.pointer("/music/duration").and_then(serde_json::Value::as_f64))
        },
        formats,
        subtitles: HashMap::new(),
        automatic_captions: HashMap::new(),
        images,
        slides,
        music_urls,
        creators: None,
        live_status: None,
        was_live: None,
    })
}

/// 解析 `video.video_model` 里的放映厅 DASH 格式；`video_model` 为空或解析失败时
/// 返回暂存错误，调用方应继续尝试 `play_addr` 回退。
fn resolve_video_model_formats(
    video: &serde_json::Value,
    formats: &mut Vec<ExternalMediaFormat>,
) -> Option<anyhow::Error> {
    let video_model = video
        .get("video_model")
        .or_else(|| video.get("videoModel"))
        .or_else(|| video.get("dynamic_video"))
        .or_else(|| video.get("dynamicVideo"))?;
    match encrypted_dash_formats(video_model) {
        Ok(model_formats) => {
            formats.extend(model_formats);
            None
        }
        Err(error) => Some(error),
    }
}

/// 从 `video.play_addr` 构造兜底的单文件 MP4 格式；没有播放地址时返回 `false`。
fn push_play_addr_format(video: &serde_json::Value, formats: &mut Vec<ExternalMediaFormat>) -> bool {
    let Some((url, fallback_urls)) = media_urls(video.get("play_addr")) else {
        return false;
    };
    let width = json_i32(video.get("width"));
    let height = json_i32(video.get("height"));
    formats.push(ExternalMediaFormat {
        format_id: Some("douyin-default".to_string()),
        url: Some(url),
        protocol: Some("https".to_string()),
        ext: Some("mp4".to_string()),
        vcodec: Some(
            if video.get("is_h265").and_then(serde_json::Value::as_i64) == Some(1) {
                "h265"
            } else {
                "h264"
            }
            .to_string(),
        ),
        acodec: Some("aac".to_string()),
        width,
        height,
        fps: None,
        tbr: None,
        vbr: None,
        abr: Some(128.0),
        dynamic_range: Some("SDR".to_string()),
        is_original: false,
        decryption_key: None,
        fallback_urls,
    });
    true
}

/// 读取当前抖音源实际生效的“优先原画”设置：源级配置优先，否则使用全局配置。
fn douyin_original_preference(source: Option<&youtube_source::Model>) -> bool {
    let source_preference = source
        .and_then(|source| source.filter_option.as_ref())
        .and_then(|value| match serde_json::from_value::<FilterOption>(value.clone()) {
            Ok(filter) => Some(filter.prefer_douyin_original),
            Err(error) => {
                warn!(
                    target: "bili_sync_rs::douyin",
                    error = %error,
                    "解析抖音源级流过滤设置失败，原画开关回退到全局配置"
                );
                None
            }
        });
    source_preference.unwrap_or_else(|| crate::config::reload_config().filter_option.prefer_douyin_original)
}

/// 构造抖音原始片源候选地址。`play_addr.uri` 不是公开作品 ID，
/// 但可以直接作为播放接口的 `video_id` 使用。
fn douyin_original_url(video: &serde_json::Value) -> Option<String> {
    let uri = video
        .get("play_addr")
        .and_then(|value| value.get("uri"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    if uri.starts_with("http") {
        return Some(uri.to_string());
    }
    reqwest::Url::parse_with_params(
        DOUYIN_PLAY_API,
        &[
            ("video_id", uri),
            ("ratio", "default"),
            ("line", "0"),
            ("improve_bitrate", "1"),
            ("watermark", "0"),
        ],
    )
    .ok()
    .map(Into::into)
}

/// 详情里的 `bit_rate` 档位都带 `data_size`；用它作为“当前最高档”的
/// 文件大小基准，避免把明显更小的默认播放流误当成原画。
fn douyin_current_max_data_size(video: &serde_json::Value) -> u64 {
    let mut max_size = video
        .get("bit_rate")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            entry
                .pointer("/play_addr/data_size")
                .and_then(serde_json::Value::as_u64)
        })
        .max()
        .unwrap_or(0);
    for key in ["play_addr", "play_addr_h264", "play_addr_265"] {
        if let Some(size) = video
            .get(key)
            .and_then(|value| value.get("data_size"))
            .and_then(serde_json::Value::as_u64)
        {
            max_size = max_size.max(size);
        }
    }
    max_size
}

fn format_pixel_area(format: &ExternalMediaFormat) -> i64 {
    match (format.width, format.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => i64::from(width) * i64::from(height),
        _ => 0,
    }
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    value
        .rsplit_once('/')
        .and_then(|(_, total)| total.parse::<u64>().ok())
        .filter(|total| *total > 0)
}

fn parse_ffprobe_fps(value: Option<&str>) -> Option<f64> {
    let value = value?;
    if let Some((numerator, denominator)) = value.split_once('/') {
        let numerator = numerator.parse::<f64>().ok()?;
        let denominator = denominator.parse::<f64>().ok()?;
        return (denominator > 0.0).then_some(numerator / denominator);
    }
    value.parse::<f64>().ok().filter(|fps| *fps > 0.0)
}

fn parse_ffprobe_bitrate(value: Option<&str>) -> Option<f64> {
    value?
        .parse::<u64>()
        .ok()
        .filter(|bitrate| *bitrate > 0)
        .map(|bitrate| bitrate as f64 / 1000.0)
}

fn douyin_original_candidate_worth_probing(
    file_size: u64,
    current_max_size: u64,
    source_area: i64,
    current_max_area: i64,
) -> bool {
    file_size > current_max_size || source_area > current_max_area
}

#[derive(Debug, Deserialize)]
struct DouyinOriginalProbe {
    #[serde(default)]
    streams: Vec<DouyinOriginalStream>,
}

#[derive(Debug, Deserialize)]
struct DouyinOriginalStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    color_transfer: Option<String>,
    width: Option<i32>,
    height: Option<i32>,
    bit_rate: Option<String>,
    avg_frame_rate: Option<String>,
}

/// 对 `ratio=default` 候选做 1 字节 Range 探测，读取重定向后的真实文件大小。
async fn probe_douyin_original_size(url: &str) -> Result<u64> {
    let client = reqwest::Client::builder()
        .user_agent(crate::http::headers::CHROME_USER_AGENT)
        .redirect(reqwest::redirect::Policy::limited(10))
        .timeout(Duration::from_secs(30))
        .build()?;
    let mut request = client
        .get(url)
        .header(reqwest::header::REFERER, "https://www.douyin.com/")
        .header(reqwest::header::ACCEPT, "*/*")
        .header(reqwest::header::RANGE, "bytes=0-0");
    if let Some(cookie) = optional_cookie_header() {
        request = request.header(reqwest::header::COOKIE, cookie);
    }
    let response = request.send().await.context("探测抖音原画候选失败")?;
    let status = response.status();
    if !status.is_success() {
        bail!("抖音原画候选返回 HTTP {status}");
    }
    if let Some(total) = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(parse_content_range_total)
    {
        return Ok(total);
    }
    response
        .content_length()
        .filter(|size| *size > 0)
        .context("抖音原画候选没有返回文件大小")
}

/// 用远程 ffprobe 校验候选的实际分辨率、帧率和编码；只有候选比现有
/// `bit_rate[]` 最高档更大，或详情标称原始尺寸更大时才调用。
async fn probe_douyin_original_format(
    url: &str,
    file_size: u64,
    duration_seconds: Option<f64>,
) -> Result<ExternalMediaFormat> {
    let headers = format!(
        "Referer: https://www.douyin.com/\r\nUser-Agent: {}\r\nAccept: */*\r\n",
        crate::http::headers::CHROME_USER_AGENT
    );
    let mut command = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffprobe"));
    command.kill_on_drop(true);
    command.args([
        "-v",
        "error",
        "-rw_timeout",
        "15000000",
        "-headers",
        &headers,
        "-show_entries",
        "stream=codec_type,codec_name,color_transfer,width,height,bit_rate,avg_frame_rate",
        "-of",
        "json",
        url,
    ]);
    let output = tokio::time::timeout(Duration::from_secs(60), command.output())
        .await
        .context("探测抖音原画候选超时")?
        .context("启动 ffprobe 探测抖音原画候选失败")?;
    if !output.status.success() {
        bail!(
            "ffprobe 探测抖音原画候选失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let probe: DouyinOriginalProbe =
        serde_json::from_slice(&output.stdout).context("解析抖音原画候选 ffprobe 输出失败")?;
    let video = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some("video"))
        .context("抖音原画候选没有视频流")?;
    let audio = probe
        .streams
        .iter()
        .find(|stream| stream.codec_type.as_deref() == Some("audio"));
    let width = video.width.filter(|value| *value > 0);
    let height = video.height.filter(|value| *value > 0);
    let vcodec = video
        .codec_name
        .as_deref()
        .map(str::to_ascii_lowercase)
        .context("抖音原画候选缺少视频编码信息")?;
    let fps = parse_ffprobe_fps(video.avg_frame_rate.as_deref());
    let bitrate = parse_ffprobe_bitrate(video.bit_rate.as_deref()).or_else(|| {
        duration_seconds
            .filter(|duration| *duration > 0.0)
            .map(|duration| file_size as f64 * 8.0 / duration / 1000.0)
    });
    let abr = audio
        .and_then(|stream| parse_ffprobe_bitrate(stream.bit_rate.as_deref()))
        .or(Some(128.0));
    let dynamic_range = video
        .color_transfer
        .as_deref()
        .filter(|value| matches!(*value, "smpte2084" | "arib-std-b67"))
        .map(|_| "HDR".to_string())
        .unwrap_or_else(|| "SDR".to_string());
    Ok(ExternalMediaFormat {
        format_id: Some("douyin-original".to_string()),
        url: Some(url.to_string()),
        protocol: Some("https".to_string()),
        ext: Some("mp4".to_string()),
        vcodec: Some(vcodec),
        acodec: Some(
            audio
                .and_then(|stream| stream.codec_name.clone())
                .unwrap_or_else(|| "none".to_string()),
        ),
        width,
        height,
        fps,
        tbr: bitrate,
        vbr: bitrate,
        abr,
        dynamic_range: Some(dynamic_range),
        is_original: true,
        decryption_key: None,
        fallback_urls: Vec::new(),
    })
}

async fn probe_douyin_original_format_candidate(
    video: &serde_json::Value,
    formats: &[ExternalMediaFormat],
) -> Option<ExternalMediaFormat> {
    if formats.iter().any(|format| format.decryption_key.is_some()) {
        return None;
    }
    let url = douyin_original_url(video)?;
    let file_size = match probe_douyin_original_size(&url).await {
        Ok(size) => size,
        Err(error) => {
            debug!(error = %error, "跳过抖音原画候选：无法探测文件大小");
            return None;
        }
    };
    let current_max_size = douyin_current_max_data_size(video);
    let current_max_area = formats.iter().map(format_pixel_area).max().unwrap_or(0);
    let source_area = match (
        video.get("width").and_then(serde_json::Value::as_i64),
        video.get("height").and_then(serde_json::Value::as_i64),
    ) {
        (Some(width), Some(height)) if width > 0 && height > 0 => width * height,
        _ => 0,
    };
    if !douyin_original_candidate_worth_probing(file_size, current_max_size, source_area, current_max_area) {
        debug!(
            file_size,
            current_max_size, source_area, current_max_area, "跳过抖音原画候选：体积和标称分辨率均不高于现有最高档"
        );
        return None;
    }
    let duration = video
        .get("duration")
        .and_then(serde_json::Value::as_f64)
        .map(|value| value / 1000.0)
        .filter(|value| *value > 0.0);
    match probe_douyin_original_format(&url, file_size, duration).await {
        Ok(format) => {
            info!(
                file_size,
                width = format.width.unwrap_or_default(),
                height = format.height.unwrap_or_default(),
                fps = format.fps.unwrap_or_default(),
                vcodec = format.vcodec.as_deref().unwrap_or("-"),
                bitrate = format.tbr.unwrap_or_default(),
                "已探测到抖音高码率原画候选，交由统一选流判断"
            );
            Some(format)
        }
        Err(error) => {
            debug!(error = %error, "跳过抖音原画候选：ffprobe 校验失败");
            None
        }
    }
}

async fn probe_douyin_original_format_candidate_if_enabled(
    video: &serde_json::Value,
    formats: &[ExternalMediaFormat],
    enabled: bool,
) -> Option<ExternalMediaFormat> {
    if !enabled {
        debug!("已关闭“优先使用抖音高码率原画”，跳过原画候选探测");
        return None;
    }
    probe_douyin_original_format_candidate(video, formats).await
}

fn native_format(value: &serde_json::Value) -> Option<ExternalMediaFormat> {
    let play_addr = value.get("play_addr")?;
    let (url, fallback_urls) = media_urls(Some(play_addr))?;
    let bitrate = value
        .get("bit_rate")
        .and_then(serde_json::Value::as_f64)
        .map(|value| value / 1000.0);
    let is_h265 = value.get("is_h265").and_then(serde_json::Value::as_i64) == Some(1)
        || value.get("is_bytevc1").and_then(serde_json::Value::as_i64) == Some(1);
    let dynamic_range = text(value, &["HDR_type", "HDR_bit"])
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "SDR".to_string());
    Some(ExternalMediaFormat {
        format_id: text(value, &["gear_name"]).or_else(|| text(play_addr, &["url_key", "uri"])),
        url: Some(url),
        protocol: Some("https".to_string()),
        ext: text(value, &["format"]).or_else(|| Some("mp4".to_string())),
        vcodec: Some(if is_h265 { "h265" } else { "h264" }.to_string()),
        acodec: Some("aac".to_string()),
        width: json_i32(play_addr.get("width")),
        height: json_i32(play_addr.get("height")),
        fps: value
            .get("FPS")
            .or_else(|| value.get("fps"))
            .and_then(serde_json::Value::as_f64),
        tbr: bitrate,
        vbr: bitrate,
        abr: Some(128.0),
        dynamic_range: Some(dynamic_range),
        is_original: false,
        decryption_key: None,
        fallback_urls,
    })
}

/// 放映厅长视频把独立视频/音频流放在 `video_model.dynamicVideo` 中，并用
/// `spade_a` 包装标准 CENC 内容密钥。该密钥是本地字节变换，不需要许可证
/// 服务器；下载仍由 UnifiedDownloader 完成，完成后交给 FFmpeg 解密合并。
fn encrypted_dash_formats(value: &serde_json::Value) -> Result<Vec<ExternalMediaFormat>> {
    let parsed;
    let root = if let Some(raw) = value.as_str() {
        // 「日常」等作品会把 `video_model` 填成空字符串或纯空白，表示没有放映厅
        // DASH 数据。这不是解析错误：当作空结果返回，让调用方继续回落到 `play_addr`。
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        parsed = serde_json::from_str::<serde_json::Value>(raw).context("解析抖音放映厅 video_model 失败")?;
        &parsed
    } else {
        value
    };
    // 解析结果是 null / 空对象 / 空数组时同样视为「没有放映厅数据」，不报错。
    let is_empty_container = root.is_null()
        || root.as_object().is_some_and(serde_json::Map::is_empty)
        || root.as_array().is_some_and(Vec::is_empty);
    if is_empty_container {
        return Ok(Vec::new());
    }
    let model = root
        .get("videoModel")
        .or_else(|| root.get("video_model"))
        .unwrap_or(root);
    let dynamic = model
        .get("dynamicVideo")
        .or_else(|| model.get("dynamic_video"))
        .unwrap_or(model);
    let video_list = dynamic
        .get("dynamic_video_list")
        .or_else(|| dynamic.get("dynamicVideoList"))
        .and_then(serde_json::Value::as_array);
    let audio_list = dynamic
        .get("dynamic_audio_list")
        .or_else(|| dynamic.get("dynamicAudioList"))
        .and_then(serde_json::Value::as_array);

    let mut formats = Vec::new();
    for item in video_list.into_iter().flatten() {
        let Some((url, fallback_urls)) = dash_urls(item) else {
            continue;
        };
        let bitrate = dash_bitrate(item);
        formats.push(ExternalMediaFormat {
            format_id: text(item, &["gear_name", "gearName", "definition"])
                .or_else(|| Some("douyin-cenc-video".to_string())),
            url: Some(url),
            protocol: Some("https".to_string()),
            ext: Some("mp4".to_string()),
            vcodec: text(item, &["codec_type", "codecType"]).or_else(|| Some("h264".to_string())),
            acodec: Some("none".to_string()),
            width: json_i32(item.get("vwidth").or_else(|| item.get("width"))),
            height: json_i32(item.get("vheight").or_else(|| item.get("height"))),
            fps: item
                .get("float_fps")
                .or_else(|| item.get("fps"))
                .and_then(serde_json::Value::as_f64),
            tbr: bitrate,
            vbr: bitrate,
            abr: None,
            dynamic_range: Some("SDR".to_string()),
            is_original: false,
            decryption_key: dash_decryption_key(item)?,
            fallback_urls,
        });
    }
    for item in audio_list.into_iter().flatten() {
        let Some((url, fallback_urls)) = dash_urls(item) else {
            continue;
        };
        let bitrate = dash_bitrate(item);
        formats.push(ExternalMediaFormat {
            format_id: text(item, &["gear_name", "gearName", "quality"])
                .or_else(|| Some("douyin-cenc-audio".to_string())),
            url: Some(url),
            protocol: Some("https".to_string()),
            ext: Some("m4a".to_string()),
            vcodec: Some("none".to_string()),
            acodec: Some("aac".to_string()),
            width: None,
            height: None,
            fps: None,
            tbr: bitrate,
            vbr: None,
            abr: bitrate,
            dynamic_range: None,
            is_original: false,
            decryption_key: dash_decryption_key(item)?,
            fallback_urls,
        });
    }
    if !formats.is_empty() {
        info!(formats = formats.len(), "已解析抖音放映厅 CENC DASH 视频/音频流");
    }
    Ok(formats)
}

fn dash_urls(value: &serde_json::Value) -> Option<(String, Vec<String>)> {
    let main = text(value, &["main_url", "mainUrl"])
        .or_else(|| image_url(value.get("main_url").or_else(|| value.get("mainUrl"))))?;
    let mut fallback = Vec::new();
    for key in ["backup_url", "backupUrl", "backup_url_1", "backupUrl1"] {
        let Some(value) = value.get(key) else {
            continue;
        };
        if let Some(url) = value.as_str().filter(|url| url.starts_with("http")) {
            fallback.push(url.to_string());
        }
        fallback.extend(
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .filter(|url| url.starts_with("http"))
                .map(str::to_string),
        );
    }
    fallback.retain(|url| url != &main);
    fallback.sort();
    fallback.dedup();
    Some((main, fallback))
}

fn dash_bitrate(value: &serde_json::Value) -> Option<f64> {
    value
        .get("avg_bitrate")
        .or_else(|| value.get("real_bitrate"))
        .or_else(|| value.get("bitrate"))
        .or_else(|| value.get("bit_rate"))
        .and_then(serde_json::Value::as_f64)
        .map(|value| if value > 10_000.0 { value / 1000.0 } else { value })
}

fn dash_decryption_key(value: &serde_json::Value) -> Result<Option<String>> {
    let encrypt_info = value.get("encrypt_info").or_else(|| value.get("encryptInfo"));
    let encrypted = value
        .get("encrypt")
        .or_else(|| encrypt_info.and_then(|value| value.get("encrypt")))
        .and_then(value_as_bool)
        .unwrap_or(false);
    let spade = text(value, &["spade_a", "spadeA"])
        .or_else(|| encrypt_info.and_then(|value| text(value, &["spade_a", "spadeA"])));
    match spade {
        Some(spade) => Ok(Some(unwrap_spade_key(&spade)?)),
        None if encrypted => bail!("抖音放映厅 CENC DASH 缺少 spade_a 内容密钥材料"),
        None => Ok(None),
    }
}

fn unwrap_spade_key(spade_a: &str) -> Result<String> {
    let spade = BASE64_STANDARD
        .decode(spade_a.trim())
        .context("抖音放映厅 spade_a 不是有效 Base64")?;
    if spade.len() < 3 {
        bail!("抖音放映厅 spade_a 长度无效");
    }
    let marker = spade[0] ^ spade[1] ^ spade[2];
    let type_length = i32::from(marker) - 0x30;
    if type_length < 1 {
        bail!("抖音放映厅 spade_a 类型长度无效");
    }
    let work_length = i32::try_from(spade.len()).unwrap_or_default() - i32::from(marker) + 0x2f;
    if work_length < 1 || 1 + work_length as usize > spade.len() {
        bail!("抖音放映厅 spade_a 工作区长度无效");
    }
    let work_length = work_length as usize;
    let type_length = type_length as usize;
    if spade.len() < type_length + 2 {
        bail!("抖音放映厅 spade_a 类型数据不完整");
    }
    let type_xor_left = spade[spade.len() - type_length - 2];
    let type_xor_right = spade[spade.len() - type_length - 1];
    let media_type = (0..type_length)
        .map(|index| type_xor_right ^ type_xor_left ^ spade[index + spade.len() - type_length])
        .collect::<Vec<_>>();
    if media_type.starts_with(b"app_v2") || media_type.starts_with(b"web_v2") {
        bail!("该抖音放映厅视频使用暂不支持的 spade v2 密钥格式");
    }

    let mut output = spade[1..1 + work_length].to_vec();
    let mut previous = 0x55_u8;
    let mut current = 0xfa_u8;
    for (index, byte) in output.iter_mut().enumerate() {
        let original = *byte;
        let mut left = original;
        let mut right = previous;
        if index & 1 != 0 {
            left = current;
            right = original;
            current = previous;
        }
        let adjustment = -0x15_i32 - i32::try_from(index.count_ones()).unwrap_or_default();
        *byte = (adjustment + i32::from(current ^ original)).rem_euclid(256) as u8;
        previous = right;
        current = left;
    }
    let key_trim = match output.first().copied() {
        Some(value @ b'0'..=b'9') => usize::from(value - b'0'),
        Some(value @ b'a'..=b'z') => usize::from(value - b'a' + 10),
        _ => bail!("抖音放映厅 spade_a 密钥长度标记无效"),
    };
    let key_end = work_length
        .checked_sub(key_trim)
        .filter(|end| *end >= 2)
        .context("抖音放映厅 spade_a 内容密钥长度无效")?;
    let key = std::str::from_utf8(&output[1..key_end]).context("抖音放映厅内容密钥不是 UTF-8 十六进制")?;
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("抖音放映厅内容密钥格式无效");
    }
    Ok(key.to_ascii_lowercase())
}

fn media_urls(value: Option<&serde_json::Value>) -> Option<(String, Vec<String>)> {
    let mut urls = value?
        .get("url_list")?
        .as_array()?
        .iter()
        .filter_map(serde_json::Value::as_str)
        .filter(|url| url.starts_with("http"))
        .map(str::to_string)
        .collect::<Vec<_>>();
    let first = urls.first()?.clone();
    urls.remove(0);
    Some((first, urls))
}

fn urls_from_value(value: Option<&serde_json::Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    ["url_list", "download_url_list"]
        .into_iter()
        .filter_map(|key| value.get(key).and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .filter(|url| url.starts_with("http"))
        .map(str::to_string)
        .collect()
}

/// 图集里的一段：图片段直接给原图地址，视频段（live photo / 视频混排）
/// 取最高码率的 MP4 地址并把该段封面静图一并留下，供下载失败时兜底。
fn image_slide(image: &serde_json::Value) -> Option<ExternalImageSlide> {
    let slide = ExternalImageSlide {
        image_urls: urls_from_value(Some(image)),
        video_urls: image_slide_video_urls(image),
        duration: image
            .pointer("/video/duration")
            .and_then(serde_json::Value::as_f64)
            .map(|value| value / 1000.0)
            .filter(|value| *value > 0.0),
    };
    slide.has_media().then_some(slide)
}

/// 取某一段的最高码率视频地址：`video.bit_rate[]` 里取 `bit_rate` 最大的一档，
/// 没有码率明细时回退 `play_addr` / `play_addr_h264` / `download_addr`。
fn image_slide_video_urls(image: &serde_json::Value) -> Vec<String> {
    let Some(video) = image.get("video").filter(|value| !value.is_null()) else {
        return Vec::new();
    };
    let mut best: Option<(f64, Vec<String>)> = None;
    for entry in video
        .get("bit_rate")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some((url, fallback_urls)) = media_urls(entry.get("play_addr")) else {
            continue;
        };
        let bitrate = entry
            .get("bit_rate")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_default();
        if best.as_ref().is_none_or(|(current, _)| bitrate > *current) {
            let mut urls = vec![url];
            urls.extend(fallback_urls);
            best = Some((bitrate, urls));
        }
    }
    if let Some((_, urls)) = best {
        return urls;
    }
    for key in [
        "play_addr",
        "play_addr_h264",
        "play_addr_265",
        "playAddr",
        "download_addr",
    ] {
        if let Some((url, fallback_urls)) = media_urls(video.get(key)) {
            let mut urls = vec![url];
            urls.extend(fallback_urls);
            return urls;
        }
    }
    Vec::new()
}

/// 图集作品的时长：视频段按原速、图片段按固定秒数累加；
/// 任一段没有时长信息时返回 None，由调用方回退到配乐时长。
fn slideshow_duration(slides: &[ExternalImageSlide]) -> Option<f64> {
    let mut total = 0.0;
    for slide in slides {
        total += if slide.is_video() {
            slide.duration?
        } else {
            SLIDESHOW_SECONDS_PER_IMAGE as f64
        };
    }
    (total > 0.0).then_some(total)
}

/// 已落盘的图片/视频/配乐片段只要超过 1KB 就视为可用，避免重复下载。
async fn media_file_ready(path: &Path) -> bool {
    tokio::fs::metadata(path)
        .await
        .is_ok_and(|metadata| metadata.len() >= 1024)
}

/// 下载图集里的一张原图（也用于视频片段失败时的封面兜底）。
async fn download_image_segment(
    downloader: &UnifiedDownloader,
    source: &youtube_source::Model,
    urls: &[String],
    path: &Path,
    ordinal: usize,
    platform: &str,
) -> Result<()> {
    if urls.is_empty() {
        bail!("{platform}图文第 {ordinal} 段没有可下载的地址");
    }
    if media_file_ready(path).await {
        return Ok(());
    }
    let temporary = path.with_extension("download");
    let url_refs = urls.iter().map(String::as_str).collect::<Vec<_>>();
    if let Err(error) = fetch_media(downloader, source, &url_refs, &temporary)
        .await
        .with_context(|| format!("使用项目统一下载器下载{platform}第 {ordinal} 段原图失败"))
    {
        let _ = remove_file_if_exists(&temporary).await;
        return Err(error);
    }
    replace_file(&temporary, path).await
}

/// 图集各段统一规格：短边按设置里的最大清晰度，等比缩放后补黑边，
/// 并把 SAR 归一化，保证后续 concat 直接拼接不出错。
fn slideshow_video_filter(width: i32, height: i32) -> String {
    format!(
        "scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:black,setsar=1,fps=30"
    )
}

/// 图集作品的视频段分页文件：整篇只有一段视频时沿用作品本身的名字
/// （例如「1 段动态 + 3 张图」的作品就是一个普通视频），
/// 多段时按 `<作品>-P01.mp4`、`-P02.mp4`…编号，逐段独立播放。
fn image_post_page_file(parent: &Path, stem: &str, page: usize, page_count: usize) -> PathBuf {
    if page_count <= 1 {
        parent.join(format!("{stem}.mp4"))
    } else {
        parent.join(format!("{stem}-P{page:02}.mp4"))
    }
}

/// 把分页文件名拆回作品名与分页号：`20260925-7689-P04` → `("20260925-7689", 4)`。
pub(crate) fn split_image_post_page_stem(stem: &str) -> Option<(&str, u32)> {
    let (base, suffix) = stem.rsplit_once("-P")?;
    if base.is_empty() || suffix.is_empty() || !suffix.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    let page = suffix.parse::<u32>().ok()?;
    (page >= 1).then_some((base, page))
}

/// 外源图集作品的落地媒体文件：单页作品就是作品文件本身；视频段作品是
/// `<作品>-P01.mp4`…`<作品>-Pnn.mp4`（按分页号升序，跳过缺失的分页）。
pub(crate) fn image_post_page_paths(output_path: &Path) -> Vec<PathBuf> {
    let single = || vec![output_path.to_path_buf()];
    let (Some(parent), Some(stem), Some(ext)) = (
        output_path.parent(),
        output_path.file_stem().and_then(|value| value.to_str()),
        output_path.extension().and_then(|value| value.to_str()),
    ) else {
        return single();
    };
    let Some((base, _)) = split_image_post_page_stem(stem) else {
        return single();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return single();
    };
    let mut pages: Vec<(u32, PathBuf)> = Vec::new();
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if !path.is_file() {
            continue;
        }
        let (Some(entry_stem), Some(entry_ext)) = (
            path.file_stem().and_then(|value| value.to_str()),
            path.extension().and_then(|value| value.to_str()),
        ) else {
            continue;
        };
        let Some((entry_base, page)) = split_image_post_page_stem(entry_stem) else {
            continue;
        };
        if entry_base == base && entry_ext.eq_ignore_ascii_case(ext) {
            pages.push((page, path));
        }
    }
    if pages.is_empty() {
        return single();
    }
    pages.sort_by_key(|left| left.0);
    pages.into_iter().map(|(_, path)| path).collect()
}

/// 图集作品对应的暂存工作目录：沿用 B 站/外源平台的同一套哈希规则
/// （`<暂存根>/<最终路径 FNV-1a 64 位哈希>/`），不另造一套，重启后仍能复用暂存内容。
fn image_post_staging_work_dir(output_path: &Path, staging_root: Option<&Path>) -> Option<PathBuf> {
    crate::workflow::staging_work_path(output_path, staging_root)?
        .parent()
        .map(Path::to_path_buf)
}

/// 把最终文件映射成暂存工作目录下的同名文件；未启用暂存时原样返回最终路径。
fn image_post_work_file(final_file: &Path, parent: &Path, work_parent: &Path) -> PathBuf {
    if work_parent == parent {
        return final_file.to_path_buf();
    }
    match final_file.file_name() {
        Some(name) => work_parent.join(name),
        None => final_file.to_path_buf(),
    }
}

/// 图集下载全部完成后的收尾：先把 `-images` 整目录搬进媒体目录（跨设备时逐文件拷贝），
/// 再逐个搬视频分页、配乐与合成 MP4。任何一步失败都保留暂存内容并向上报错。
async fn commit_image_post_staging(
    platform: &str,
    image_dir: &Path,
    final_image_dir: &Path,
    staged_moves: &[(PathBuf, PathBuf)],
) -> Result<()> {
    crate::workflow::move_staged_dir(image_dir, final_image_dir)
        .await
        .with_context(|| format!("把{platform}图集图片目录搬入媒体目录失败"))?;
    for (from, to) in staged_moves {
        crate::workflow::move_staged_file(from, to).await.with_context(|| {
            format!(
                "把{platform}图集暂存文件搬入媒体目录失败: {} -> {}",
                from.display(),
                to.display()
            )
        })?;
    }
    Ok(())
}

/// 图集里真正需要写 `<作品>-images/` 的图片段数量。
///
/// 视频段的封面图只用于兜底生成静止片段，不算原图，因此不参与计数。
fn image_post_image_segment_count(segments: &[ExternalImageSlide]) -> usize {
    segments.iter().filter(|segment| !segment.is_video()).count()
}

/// 准备图集原图目录：只有存在图片段时才创建，纯视频段作品不建空目录。
async fn prepare_image_post_image_dir(image_dir: &Path, segments: &[ExternalImageSlide]) -> Result<()> {
    if image_post_image_segment_count(segments) == 0 {
        return Ok(());
    }
    tokio::fs::create_dir_all(image_dir).await?;
    Ok(())
}

/// 删除图集遗留的空 `<作品>-images/` 目录；只删空目录，目录不存在/非空都忽略。
async fn remove_image_dir_if_empty(image_dir: &Path) {
    match tokio::fs::remove_dir(image_dir).await {
        Ok(()) => debug!(path = %image_dir.display(), "已清理空的图集图片目录"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
        Err(error) => warn!(path = %image_dir.display(), %error, "清理空的图集图片目录失败"),
    }
}

/// 落地图集作品（图文、图片贴、多段动态）。
///
/// 规则：
/// - 图片段 → `<作品>-images/NN.jpg` 原图，前端「查看图片」按顺序浏览；
/// - 视频段 → 每一段都是一个独立视频文件：多段时按 `<作品>-P01.mp4`、`-P02.mp4`…
///   编号，前端与媒体库都能逐段播放、互相切换，不再合并成一条长视频；
/// - 整篇只有图片时才合成幻灯片 MP4，保证媒体库里有可播放的条目。
///
/// 返回作品的主媒体文件（纯图片作品是幻灯片，视频段作品是第一个分页），
/// 调用方用它生成封面、NFO 等附属文件。
pub(crate) async fn download_image_post(
    downloader: &UnifiedDownloader,
    metadata: &ExternalMediaMetadata,
    output_path: &Path,
    filter: &FilterOption,
    source: &youtube_source::Model,
    staging_root: Option<&Path>,
) -> Result<PathBuf> {
    let platform = if crate::tiktok::is_tiktok_source(source) {
        "TikTok"
    } else {
        "抖音"
    };
    let parent = output_path
        .parent()
        .with_context(|| format!("{platform}图文输出路径没有父目录"))?;
    let stem = output_path
        .file_stem()
        .and_then(|value| value.to_str())
        .with_context(|| format!("{platform}图文输出文件名无效"))?;
    // 配置了下载暂存目录时，图集所有产物（`-images` 目录、视频段分页、配乐、合成 MP4、
    // 段级 `.download` 临时文件）都先写进暂存区，全部成功后再一次性搬进媒体目录；
    // 暂存关闭时工作目录就是媒体目录，行为与旧版本完全一致。
    let work_dir = image_post_staging_work_dir(output_path, staging_root);
    if let Some(dir) = work_dir.as_deref() {
        tokio::fs::create_dir_all(dir)
            .await
            .with_context(|| format!("创建{platform}图集下载暂存目录失败: {}", dir.display()))?;
    }
    let work_parent = work_dir.as_deref().unwrap_or(parent);
    let image_dir = work_parent.join(format!("{stem}-images"));
    let final_image_dir = parent.join(format!("{stem}-images"));

    let segments = metadata.slideshow_segments();
    if segments.is_empty() {
        bail!("{platform}图文作品没有可下载的图片或视频片段");
    }
    // 纯视频段的图文作品不需要原图目录；只有真的存在图片段时才创建
    // `<作品>-images/`，否则媒体目录里会留下一个空目录。
    let image_segment_count = image_post_image_segment_count(&segments);
    prepare_image_post_image_dir(&image_dir, &segments).await?;
    let video_segment_count = segments.iter().filter(|segment| segment.is_video()).count();
    let max_short_edge = quality_height(filter.video_max_quality).clamp(360, 2160);
    let width = max_short_edge - (max_short_edge % 2);
    let height = ((i64::from(width) * 16 / 9) as i32).max(width) & !1;

    let mut image_paths: Vec<PathBuf> = Vec::new();
    let mut page_paths: Vec<PathBuf> = Vec::with_capacity(video_segment_count);
    // 需要从暂存搬到媒体目录的文件：(暂存工作路径, 最终路径)。
    let mut staged_moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        // 序号按作品内的段顺序连续编号，视频段不会挤掉后面图片段的编号。
        let ordinal = index + 1;
        if !segment.is_video() {
            let final_path = final_image_dir.join(format!("{ordinal:02}.jpg"));
            if media_file_ready(&final_path).await {
                image_paths.push(final_path);
                continue;
            }
            let path = image_dir.join(format!("{ordinal:02}.jpg"));
            download_image_segment(downloader, source, &segment.image_urls, &path, ordinal, platform).await?;
            image_paths.push(path);
            continue;
        }
        let page = page_paths.len() + 1;
        let target = image_post_page_file(parent, stem, page, video_segment_count);
        page_paths.push(target.clone());
        let work_target = image_post_work_file(&target, parent, work_parent);
        if work_target != target && media_file_ready(&work_target).await {
            // 上一次进程被中断时已经下好的分页，直接复用并在收尾时搬运。
            staged_moves.push((work_target, target));
            continue;
        }
        if media_file_ready(&target).await {
            continue;
        }
        // 早前版本把视频段当临时片段下到 `-images/NN.mp4` 再合并成一条视频，
        // 这里优先复用已经下好的片段，升级后不重复消耗用户流量。
        let cached = final_image_dir.join(format!("{ordinal:02}.mp4"));
        if media_file_ready(&cached).await {
            crate::workflow::move_staged_file(&cached, &work_target).await?;
        } else {
            download_image_post_segment(
                downloader,
                source,
                segment,
                &work_target,
                &image_dir.join(format!("{ordinal:02}.jpg")),
                ordinal,
                width,
                height,
                platform,
            )
            .await?;
        }
        if work_target != target {
            staged_moves.push((work_target, target));
        }
    }

    if video_segment_count == 0 {
        let music_path = parent.join(format!("{stem}-music.mp3"));
        let work_music_path = image_post_work_file(&music_path, parent, work_parent);
        let mut music_for_compose: Option<PathBuf> = None;
        if !metadata.music_urls.is_empty() {
            if media_file_ready(&work_music_path).await {
                if work_music_path != music_path {
                    staged_moves.push((work_music_path.clone(), music_path.clone()));
                }
                music_for_compose = Some(work_music_path);
            } else if !media_file_ready(&music_path).await {
                let temporary = work_parent.join(format!("{stem}-music.download"));
                let urls = metadata.music_urls.iter().map(String::as_str).collect::<Vec<_>>();
                if let Err(error) = fetch_media(downloader, source, &urls, &temporary)
                    .await
                    .with_context(|| format!("使用项目统一下载器下载{platform}图文配乐失败"))
                {
                    let _ = remove_file_if_exists(&temporary).await;
                    return Err(error);
                }
                replace_file(&temporary, &work_music_path).await?;
                if work_music_path != music_path {
                    staged_moves.push((work_music_path.clone(), music_path.clone()));
                }
                music_for_compose = Some(work_music_path);
            } else {
                music_for_compose = Some(music_path.clone());
            }
        }
        let has_music = music_for_compose.is_some();
        if !source.generate_image_post_video {
            // 关闭图文视频合成时只保留原图（以及可选配乐），避免为静态图片启动
            // 高分辨率 H.264 编码。旧版本留下的幻灯片 MP4 一并清理。
            commit_image_post_staging(platform, &image_dir, &final_image_dir, &staged_moves).await?;
            remove_file_if_exists(output_path).await?;
            info!(
                aweme_id = %metadata.id,
                images = image_paths.len(),
                path = %output_path.display(),
                "{platform}图集原图已保存，已按视频源设置跳过幻灯片 MP4 合成"
            );
            return Ok(output_path.to_path_buf());
        }
        let work_output_path = image_post_work_file(output_path, parent, work_parent);
        compose_image_slideshow(
            platform,
            &image_paths,
            &work_output_path,
            music_for_compose.as_deref(),
            width,
            height,
        )
        .await?;
        if work_output_path != output_path {
            staged_moves.push((work_output_path, output_path.to_path_buf()));
        }
        commit_image_post_staging(platform, &image_dir, &final_image_dir, &staged_moves).await?;
        info!(
            aweme_id = %metadata.id,
            segments = segments.len(),
            music = has_music,
            path = %output_path.display(),
            "{platform}图集原图、配乐和幻灯片 MP4 合成完成"
        );
        return Ok(output_path.to_path_buf());
    }

    commit_image_post_staging(platform, &image_dir, &final_image_dir, &staged_moves).await?;
    if image_segment_count == 0 {
        // 纯视频段的图文作品不该有 `<作品>-images/`：顺手清掉旧版本或历史残留的空目录。
        remove_image_dir_if_empty(&final_image_dir).await;
    }
    // 视频段各自成页后，作品目录里不能再留上一版合并出来的 `<作品>.mp4`，
    // 否则媒体库里同一作品会同时出现「合并版」和「分页版」。
    cleanup_stale_image_post_pages(output_path, parent, stem, &page_paths).await?;
    let primary = page_paths.first().cloned().unwrap_or_else(|| output_path.to_path_buf());
    info!(
        aweme_id = %metadata.id,
        image_segments = image_paths.len(),
        video_segments = page_paths.len(),
        path = %primary.display(),
        "{platform}图集各段下载完成：{} 张原图、{} 个视频分页",
        image_paths.len(),
        page_paths.len()
    );
    Ok(primary)
}

/// 下载图集里的一个视频段；失败时用该段封面静图生成 3 秒静止片段顶替，
/// 保证分页编号不出现缺口（与图片段的时长规则一致）。
#[allow(clippy::too_many_arguments)]
async fn download_image_post_segment(
    downloader: &UnifiedDownloader,
    source: &youtube_source::Model,
    segment: &ExternalImageSlide,
    target: &Path,
    fallback_image: &Path,
    ordinal: usize,
    width: i32,
    height: i32,
    platform: &str,
) -> Result<()> {
    let temporary = target.with_extension("download");
    let urls = segment.video_urls.iter().map(String::as_str).collect::<Vec<_>>();
    let result = if urls.is_empty() {
        Err(anyhow!("{platform}图集第 {ordinal} 段没有可下载的视频地址"))
    } else {
        fetch_media(downloader, source, &urls, &temporary)
            .await
            .with_context(|| format!("使用项目统一下载器下载{platform}第 {ordinal} 段视频片段失败"))
    };
    match result {
        Ok(()) => replace_file(&temporary, target).await,
        Err(error) => {
            let _ = remove_file_if_exists(&temporary).await;
            if segment.image_urls.is_empty() {
                return Err(error);
            }
            warn!(
                index = ordinal,
                %error,
                "{platform}图集第 {} 段视频片段下载失败，改用该段封面静图生成静止片段",
                ordinal
            );
            // 纯视频段的图文作品没有提前创建 `-images/`，回退用封面图生成
            // 静止片段时临时建出来（仍然落在暂存目录/媒体目录内，收尾会清理）。
            if let Some(fallback_parent) = fallback_image.parent() {
                tokio::fs::create_dir_all(fallback_parent)
                    .await
                    .with_context(|| format!("创建{platform}图集封面兜底目录失败: {}", fallback_parent.display()))?;
            }
            download_image_segment(
                downloader,
                source,
                &segment.image_urls,
                fallback_image,
                ordinal,
                platform,
            )
            .await?;
            compose_still_page(fallback_image, target, width, height, platform).await
        }
    }
}

/// 用一张静态图生成固定时长的无声片段，编码规格与幻灯片保持一致。
async fn compose_still_page(image_path: &Path, target: &Path, width: i32, height: i32, platform: &str) -> Result<()> {
    let temporary = target.with_extension("still.mp4");
    let result = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffmpeg"))
        .args(["-y", "-loop", "1", "-framerate", "30", "-i"])
        .arg(image_path)
        .args(["-t", &SLIDESHOW_SECONDS_PER_IMAGE.to_string()])
        .args(["-vf", &slideshow_video_filter(width, height)])
        .args([
            "-an",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&temporary)
        .output()
        .await
        .with_context(|| format!("启动 ffmpeg 生成{platform}图集静止片段失败"))?;
    if !result.status.success() {
        let _ = remove_file_if_exists(&temporary).await;
        bail!("ffmpeg 生成{platform}图集静止片段失败：{}", process_error(&result));
    }
    replace_file(&temporary, target).await
}

/// 视频段各自成页后清理旧版残留：删掉上一版合并出来的 `<作品>.mp4`，
/// 以及分页数变少后编号超出的旧分页（连同它们的缩略图、信息文件）。
async fn cleanup_stale_image_post_pages(
    output_path: &Path,
    parent: &Path,
    stem: &str,
    page_paths: &[PathBuf],
) -> Result<()> {
    if !page_paths.iter().any(|path| path == output_path) && tokio::fs::try_exists(output_path).await? {
        remove_file_if_exists(output_path).await?;
        info!(
            path = %output_path.display(),
            "已删除旧版本合并出来的图集 MP4（视频段现在各自成页）"
        );
    }
    let keep = page_paths.len();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Ok(());
    };
    for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&format!("{stem}-P")) else {
            continue;
        };
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let Ok(page) = rest[..digits].parse::<usize>() else {
            continue;
        };
        let tail = &rest[digits..];
        if page <= keep || (!tail.is_empty() && !tail.starts_with('.') && !tail.starts_with('-')) {
            continue;
        }
        remove_file_if_exists(&path).await?;
        debug!(path = %path.display(), "已清理多余图集分页文件");
    }
    Ok(())
}

/// 纯图片作品的幻灯片合成：按顺序把每张原图铺成固定时长，再混入作品配乐。
async fn compose_image_slideshow(
    platform: &str,
    segment_paths: &[PathBuf],
    output_path: &Path,
    music_path: Option<&Path>,
    width: i32,
    height: i32,
) -> Result<()> {
    if segment_paths.is_empty() {
        bail!("{platform}图文作品没有可合成的原图");
    }

    let parent = output_path.parent().context("图文输出路径没有父目录")?;
    let stem = output_path
        .file_stem()
        .and_then(|value| value.to_str())
        .context("图文输出文件名无效")?;
    let concat_path = parent.join(format!("{stem}-images.concat"));
    let quote_path = |path: &Path| path.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
    let mut concat = String::new();
    for path in segment_paths {
        concat.push_str(&format!(
            "file '{}'\nduration {SLIDESHOW_SECONDS_PER_IMAGE}\n",
            quote_path(path)
        ));
    }
    concat.push_str(&format!("file '{}'\n", quote_path(segment_paths.last().unwrap())));
    tokio::fs::write(&concat_path, concat.as_bytes()).await?;

    let total_seconds = u64::try_from(segment_paths.len())
        .unwrap_or(1)
        .saturating_mul(SLIDESHOW_SECONDS_PER_IMAGE)
        .max(3);
    let temporary = output_path.with_extension("slideshow.mp4");
    let mut command = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffmpeg"));
    command
        .args(["-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&concat_path);
    if let Some(music_path) = music_path {
        command.args(["-stream_loop", "-1", "-i"]).arg(music_path);
    }
    command.args(["-vf", &slideshow_video_filter(width, height)]).args([
        "-t",
        &total_seconds.to_string(),
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
    ]);
    if music_path.is_some() {
        command.args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0?",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
        ]);
    } else {
        command.arg("-an");
    }
    let result = command
        .arg(&temporary)
        .output()
        .await
        .with_context(|| format!("启动 ffmpeg 生成{platform}图文幻灯片失败"))?;
    let _ = remove_file_if_exists(&concat_path).await;
    if !result.status.success() {
        let _ = remove_file_if_exists(&temporary).await;
        bail!("ffmpeg 生成{platform}图文 MP4 失败：{}", process_error(&result));
    }
    replace_file(&temporary, output_path).await
}

/// 使用 FFmpeg 的 mov CENC 解密能力处理放映厅独立音视频流，并保持项目原有
/// `-c copy` 合并方式，不进行二次编码。
pub(crate) async fn merge_encrypted_dash(
    video_path: &Path,
    video_key: &str,
    audio_path: &Path,
    audio_key: &str,
    output_path: &Path,
) -> Result<()> {
    validate_content_key(video_key)?;
    validate_content_key(audio_key)?;
    remove_file_if_exists(output_path).await?;
    let output = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffmpeg"))
        .args(["-y", "-decryption_key", video_key, "-i"])
        .arg(video_path)
        .args(["-decryption_key", audio_key, "-i"])
        .arg(audio_path)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
        ])
        .arg(output_path)
        .output()
        .await
        .context("启动 FFmpeg 解密合并抖音放映厅 CENC DASH 失败")?;
    if !output.status.success() {
        remove_file_if_exists(output_path).await?;
        bail!("FFmpeg 解密合并抖音放映厅 CENC DASH 失败：{}", process_error(&output));
    }
    verify_playable_media(output_path).await?;
    info!(path = %output_path.display(), "抖音放映厅 CENC DASH 已解密并合并为可播放 MP4");
    Ok(())
}

pub(crate) async fn decrypt_dash_stream(input_path: &Path, key: &str, output_path: &Path) -> Result<()> {
    validate_content_key(key)?;
    remove_file_if_exists(output_path).await?;
    let output = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffmpeg"))
        .args(["-y", "-decryption_key", key, "-i"])
        .arg(input_path)
        .args(["-map", "0", "-c", "copy", "-movflags", "+faststart"])
        .arg(output_path)
        .output()
        .await
        .context("启动 FFmpeg 解密抖音放映厅 CENC 媒体失败")?;
    if !output.status.success() {
        remove_file_if_exists(output_path).await?;
        bail!("FFmpeg 解密抖音放映厅 CENC 媒体失败：{}", process_error(&output));
    }
    verify_playable_media(output_path).await?;
    Ok(())
}

fn validate_content_key(key: &str) -> Result<()> {
    if key.len() != 32 || !key.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("抖音放映厅 CENC 内容密钥格式无效");
    }
    Ok(())
}

async fn verify_playable_media(path: &Path) -> Result<()> {
    let output = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffmpeg"))
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-t", "2", "-f", "null", "-"])
        .output()
        .await
        .context("启动 FFmpeg 校验抖音放映厅解密结果失败")?;
    if !output.status.success() || !output.stderr.is_empty() {
        bail!("抖音放映厅 CENC 解密结果不可播放：{}", process_error(&output));
    }
    Ok(())
}

/// 检测抖音媒体文件是否为 CENC 加密（付费未购买时下载到的是密文）。
///
/// 免费视频的 `stsd` 采样项是 `avc1`/`mp4a` 且没有 `senc` 加密盒；付费短剧未购买时
/// API 只返回 `er=1` 加密直链（无 `spade_a` 解密密钥），下载后的文件带
/// `encv`/`enca` 采样与 `senc`/`saio`/`saiz` 盒。该检测只顺序读取 MP4 盒子头部，
/// 跳过大 `mdat`，对本地文件开销极小。
fn detect_cenc_encrypted_media_file(path: &Path) -> std::io::Result<bool> {
    let mut file = std::fs::File::open(path)?;
    let file_len = file.metadata()?.len();
    let mut encrypted = false;
    scan_mp4_boxes(&mut file, 0, file_len, 0, &mut encrypted)?;
    Ok(encrypted)
}

fn scan_mp4_boxes(
    file: &mut std::fs::File,
    start: u64,
    end: u64,
    depth: usize,
    encrypted: &mut bool,
) -> std::io::Result<()> {
    if *encrypted || depth > 32 {
        return Ok(());
    }
    let mut pos = start;
    while pos + 8 <= end {
        file.seek(SeekFrom::Start(pos))?;
        let mut header = [0u8; 16];
        file.read_exact(&mut header[..8])?;
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let box_type = [header[4], header[5], header[6], header[7]];
        let (box_size, header_len) = match size32 {
            0 => (end - pos, 8usize),
            1 => {
                file.read_exact(&mut header[8..16])?;
                let large = u64::from_be_bytes(header[8..16].try_into().expect("8 字节大尺寸盒子头"));
                (large, 16usize)
            }
            size => (u64::from(size), 8usize),
        };
        if box_size < header_len as u64 || pos + box_size > end {
            // 盒子尺寸越界说明不是标准 MP4 或文件已损坏，停止解析避免误判。
            return Ok(());
        }
        match &box_type {
            b"stsd" => {
                // stsd 是 FullBox：version/flags(4) + entry_count(4) + 首个 sample entry 类型。
                let entry_offset = pos + header_len as u64 + 8;
                if entry_offset + 4 <= pos + box_size {
                    file.seek(SeekFrom::Start(entry_offset))?;
                    let mut entry = [0u8; 4];
                    file.read_exact(&mut entry)?;
                    if entry == *b"encv" || entry == *b"enca" {
                        *encrypted = true;
                        return Ok(());
                    }
                }
            }
            b"senc" | b"pssh" => {
                *encrypted = true;
                return Ok(());
            }
            b"schm" => {
                // schm 是 FullBox：version/flags(4) + scheme_type(4)。
                let scheme_offset = pos + header_len as u64 + 4;
                if scheme_offset + 4 <= pos + box_size {
                    file.seek(SeekFrom::Start(scheme_offset))?;
                    let mut scheme = [0u8; 4];
                    file.read_exact(&mut scheme)?;
                    if matches!(&scheme, b"cenc" | b"cbcs" | b"cens" | b"cbc1") {
                        *encrypted = true;
                        return Ok(());
                    }
                }
            }
            b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" | b"edts" | b"udta" | b"meta" | b"ipro" | b"sinf"
            | b"schi" | b"moof" | b"traf" => {
                // meta 是 FullBox，子盒从 version/flags 之后开始。
                let child_start = pos + header_len as u64 + if box_type == *b"meta" { 4 } else { 0 };
                if child_start < pos + box_size {
                    scan_mp4_boxes(file, child_start, pos + box_size, depth + 1, encrypted)?;
                }
                if *encrypted {
                    return Ok(());
                }
            }
            _ => {}
        }
        pos += box_size;
    }
    Ok(())
}

/// 判断抖音媒体文件是否带 CENC 加密盒（未购买付费内容的可靠特征）。
/// 读取失败时按“未加密”处理并告警，避免阻断正常下载。
pub(crate) async fn is_cenc_encrypted_media(path: &Path) -> bool {
    let path = path.to_path_buf();
    let display_path = path.display().to_string();
    tokio::task::spawn_blocking(move || detect_cenc_encrypted_media_file(&path))
        .await
        .map(|result| match result {
            Ok(encrypted) => encrypted,
            Err(error) => {
                warn!(path = %display_path, error = %error, "检测抖音媒体文件加密状态失败，按未加密处理");
                false
            }
        })
        .unwrap_or(false)
}

/// 为付费/加密内容生成 0 字节占位文件（与 B 站充电视频占位一致）。
/// 已存在非空媒体文件时保留（可能是购买后下载的真实媒体）。
pub(crate) async fn create_paid_placeholder(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("创建抖音付费占位目录失败: {}", parent.display()))?;
    }
    match tokio::fs::metadata(path).await {
        Ok(meta) if meta.is_file() && meta.len() > 0 => return Ok(()),
        Ok(_) => {
            if let Err(error) = remove_file_if_exists(path).await {
                warn!(path = %path.display(), error = %error, "清理抖音付费占位前的旧文件失败");
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context(format!("检查抖音付费占位文件失败: {}", path.display())),
    }
    tokio::fs::File::create(path)
        .await
        .with_context(|| format!("创建抖音付费占位文件失败: {}", path.display()))?;
    Ok(())
}

/// 下载抖音弹幕并写入 ASS；图文或无弹幕作品直接跳过，不落检查标记。
pub(crate) async fn download_danmaku(metadata: &ExternalMediaMetadata, output_path: &Path, title: &str) -> Result<()> {
    migrate_douyin_sidecar_names(output_path).await?;
    let ass_path = douyin_ass_path(output_path);
    if tokio::fs::metadata(&ass_path)
        .await
        .is_ok_and(|metadata| metadata.len() > 0)
    {
        return Ok(());
    }
    if metadata.is_slideshow() {
        debug!(aweme_id = %metadata.id, "抖音图文作品没有视频弹幕，跳过");
        return Ok(());
    }
    let duration = metadata.duration.map(|value| value.ceil() as i32).unwrap_or(1).max(1);
    let danmaku = fetch_aweme_danmaku(&metadata.id, duration).await?;
    if danmaku.is_empty() {
        info!(aweme_id = %metadata.id, "抖音视频没有可下载的弹幕，跳过");
        return Ok(());
    }
    let count = danmaku.len();
    let elems = danmaku
        .into_iter()
        .map(|item| DanmakuElem {
            id: item.danmaku_id.parse().unwrap_or_default(),
            progress: item.offset_time,
            mode: 1,
            fontsize: 25,
            color: 0xFFFFFF,
            mid_hash: item.user_id,
            content: item.text,
            ctime: 0,
            weight: i32::try_from(item.digg_count).unwrap_or(i32::MAX),
            action: String::new(),
            pool: 0,
            dmid_str: item.danmaku_id,
            attr: 0,
        })
        .collect();
    write_danmaku_ass(output_path, title, duration, elems).await?;
    info!(aweme_id = %metadata.id, count, path = %ass_path.display(), "抖音视频「{}」弹幕 ASS 生成完成", title);
    Ok(())
}

fn douyin_ass_path(output_path: &Path) -> PathBuf {
    output_path.with_extension("zh-CN.default.ass")
}

/// 兼容旧版本：把 `视频.ass` 改为媒体库可识别的默认语言后缀，并清理
/// 已经无用途的 `.danmaku.json` 中间文件。
pub(crate) async fn migrate_douyin_sidecar_names(output_path: &Path) -> Result<()> {
    let legacy_ass = output_path.with_extension("ass");
    let target_ass = douyin_ass_path(output_path);
    if tokio::fs::metadata(&legacy_ass).await.is_ok() {
        if tokio::fs::metadata(&target_ass).await.is_err() {
            tokio::fs::rename(&legacy_ass, &target_ass)
                .await
                .with_context(|| format!("迁移抖音 ASS 文件名失败: {}", legacy_ass.display()))?;
        } else {
            remove_file_if_exists(&legacy_ass).await?;
        }
    }
    for suffix in ["danmaku.json", "danmaku.json.download", "danmaku.checked"] {
        let path = output_path.with_extension(suffix);
        if let Err(error) = remove_file_if_exists(&path).await {
            warn!(path = %path.display(), error = %error, "清理抖音弹幕 JSON 失败");
        }
    }
    Ok(())
}

/// 拉取图文作品的原图/配乐：抖音走自身 Cookie + Referer；TikTok 走
/// curl-impersonate（其图片与音频 CDN 同样按 TLS/JA3 指纹拒绝普通客户端，
/// 实测 reqwest 直连直接失败，curl-impersonate 返回 200）。
async fn fetch_media(
    downloader: &UnifiedDownloader,
    source: &youtube_source::Model,
    urls: &[&str],
    path: &Path,
) -> Result<()> {
    if crate::tiktok::is_tiktok_source(source) {
        return crate::tiktok::fetch_tiktok_media_with_impersonation(urls, path).await;
    }
    let cookie = cookie_header()?;
    downloader
        .fetch_with_fallback_with_referer_and_cookie(urls, path, "https://www.douyin.com/", &cookie)
        .await
}

async fn write_danmaku_ass(
    output_path: &Path,
    title: &str,
    duration_seconds: i32,
    danmaku: Vec<DanmakuElem>,
) -> Result<()> {
    let ass_path = douyin_ass_path(output_path);
    let temporary = output_path.with_extension("ass.download");
    let page = BiliPageInfo {
        cid: 0,
        page: 1,
        name: title.to_string(),
        duration: u32::try_from(duration_seconds.max(0)).unwrap_or_default(),
        first_frame: None,
        dimension: None,
    };
    let writer = DanmakuWriter::new(&page, danmaku.into_iter().map(Into::into).collect());
    if let Err(error) = writer.write(temporary.clone()).await {
        let _ = remove_file_if_exists(&temporary).await;
        return Err(error).context("生成抖音 ASS 弹幕失败");
    }
    replace_file(&temporary, &ass_path).await
}

fn quality_height(quality: VideoQuality) -> i32 {
    match quality {
        VideoQuality::Quality360p => 360,
        VideoQuality::Quality480p => 480,
        VideoQuality::Quality720p => 720,
        VideoQuality::Quality1080p
        | VideoQuality::Quality1080pPLUS
        | VideoQuality::Quality1080p60
        | VideoQuality::QualityAiRepair => 1080,
        VideoQuality::Quality4k | VideoQuality::QualityHdr | VideoQuality::QualityDolby => 2160,
        VideoQuality::Quality8k => 4320,
    }
}

fn json_i32(value: Option<&serde_json::Value>) -> Option<i32> {
    value
        .and_then(serde_json::Value::as_i64)
        .and_then(|value| i32::try_from(value).ok())
}

async fn replace_file(source: &Path, target: &Path) -> Result<()> {
    if tokio::fs::try_exists(target).await? {
        tokio::fs::remove_file(target).await?;
    }
    tokio::fs::rename(source, target)
        .await
        .with_context(|| format!("保存抖音下载文件失败: {}", target.display()))
}

async fn remove_file_if_exists(path: &Path) -> Result<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn process_error(output: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    } else {
        stderr
    }
}

fn text(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(|value| {
            value
                .as_str()
                .map(str::to_string)
                .or_else(|| value.as_i64().map(|value| value.to_string()))
        })
        .filter(|value| !value.is_empty())
}

fn integer(value: &serde_json::Value, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(serde_json::Value::as_i64)
}

/// 迁移旧版抖音凭证文件到数据库（升级兼容；成功后删除旧文件）。
pub(crate) async fn migrate_legacy_douyin_credentials() -> Result<()> {
    let _ = crate::credential_store::migrate_file_to_db(
        crate::credential_store::keys::DOUYIN_COOKIES,
        &CONFIG_DIR.join("douyin-cookies.txt"),
        is_netscape_douyin_cookie_file,
    )
    .await?;
    let _ = crate::credential_store::migrate_file_to_db(
        crate::credential_store::keys::DOUYIN_SECSDK,
        &douyin_secsdk_path(),
        |contents| serde_json::from_str::<serde_json::Value>(contents).is_ok(),
    )
    .await?;
    for (key, name, valid) in [
        (
            crate::credential_store::keys::DOUYIN_MSTOKEN,
            "douyin-mstoken.txt",
            valid_ms_token as fn(&str) -> bool,
        ),
        (
            crate::credential_store::keys::DOUYIN_WEBID,
            "douyin-webid.txt",
            valid_webid as fn(&str) -> bool,
        ),
        (
            crate::credential_store::keys::DOUYIN_VERIFY_FP,
            "douyin-verify-fp.txt",
            valid_verify_fp as fn(&str) -> bool,
        ),
    ] {
        if crate::credential_store::has(key) {
            continue;
        }
        let path = CONFIG_DIR.join(name);
        let Ok(value) = tokio::fs::read_to_string(&path).await else {
            continue;
        };
        let value = value.trim();
        if !valid(value) {
            continue;
        }
        crate::credential_store::set(key, value).await?;
        let _ = tokio::fs::remove_file(&path).await;
        info!(target: "bili_sync_rs::douyin", key, "已将旧版抖音凭证文件迁移到数据库并删除");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 游客 Cookie（只有 ttwid / UIFID / fpk 这类设备字段）必须识别为「未登录」，
    /// 否则导入会假成功，随后作者作品、收藏夹、我的喜欢全部失败。
    #[test]
    fn guest_douyin_cookie_file_has_no_login_cookie() {
        let guest = "# Netscape HTTP Cookie File\n\
                     .douyin.com\tTRUE\t/\tTRUE\t1817540764\tUIFID_TEMP\tabc\n\
                     .douyin.com\tTRUE\t/\tTRUE\t1826457384\tttwid\txyz\n";
        assert!(is_netscape_douyin_cookie_file(guest));
        assert_eq!(douyin_login_cookie_name(guest), None);
    }

    /// 网页端收藏夹响应：`aweme_list` + `has_more`(0/1) + `cursor`，标题集号要解析出来。
    #[test]
    fn parses_douyin_collection_web_page() {
        let response = serde_json::json!({
            "aweme_list": [
                {"aweme_id": "7001", "desc": "第2集 测试", "author": {"nickname": "甲"}},
                {"aweme_id": "7002", "desc": "普通视频", "author": {"nickname": "乙"}}
            ],
            "has_more": 1,
            "cursor": 20
        });
        let (posts, has_more, cursor) = parse_collection_web_page(&response);
        assert_eq!(
            posts.iter().map(|post| post.id.as_str()).collect::<Vec<_>>(),
            ["7001", "7002"]
        );
        assert_eq!(posts[0].episode_number, Some(2));
        assert!(has_more);
        assert_eq!(cursor, Some(20));
    }

    /// 兼容 `items` 字段；`has_more` 缺失/为 0 时不得继续翻页。
    #[test]
    fn parses_douyin_collection_web_page_items_fallback() {
        let response = serde_json::json!({"items": [{"aweme_id": "8001"}], "has_more": 0});
        let (posts, has_more, cursor) = parse_collection_web_page(&response);
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].id, "8001");
        assert!(!has_more);
        assert_eq!(cursor, None);
    }

    /// 只要带登录会话 Cookie（含 `#HttpOnly_` 前缀写法）就应放行。
    #[test]
    fn douyin_cookie_file_with_session_cookie_is_accepted() {
        let logged_in = "# Netscape HTTP Cookie File\n\
                          #HttpOnly_.douyin.com\tTRUE\t/\tTRUE\t1817540764\tsessionid\tabc\n\
                          .douyin.com\tTRUE\t/\tTRUE\t1826457384\tttwid\txyz\n";
        assert_eq!(douyin_login_cookie_name(logged_in).as_deref(), Some("sessionid"));
        let sid_tt = "# Netscape HTTP Cookie File\n\
                      .douyin.com\tTRUE\t/\tTRUE\t1817540764\tuid_tt\tabc\n";
        assert_eq!(douyin_login_cookie_name(sid_tt).as_deref(), Some("uid_tt"));
    }

    /// 合集链接的多种形态都要能取到 mix_id；作者主页链接不能被误判。
    #[test]
    fn parses_douyin_mix_id_from_supported_links() {
        assert_eq!(
            mix_id_from_url("https://www.douyin.com/collection/7600294985053702190?modal_id=7604472777650785551"),
            Some("7600294985053702190")
        );
        assert_eq!(
            mix_id_from_url(
                "https://www.iesdouyin.com/share/mix/detail/7601109847681009715/?schema_type=24&object_id=7601109847681009715&from_ssr=1"
            ),
            Some("7601109847681009715")
        );
        assert_eq!(
            mix_id_from_url("https://www.douyin.com/mix/7600294985053702190"),
            Some("7600294985053702190")
        );
        assert_eq!(mix_id_from_url("https://example.com/anything?mix_id=789"), Some("789"));
        assert_eq!(
            mix_id_from_url("https://www.douyin.com/collection/123?collection_id=456"),
            Some("123")
        );
        assert_eq!(mix_id_from_url("https://www.douyin.com/user/MS4wLjABAAAAtest"), None);
    }

    /// 合集元信息：名字、作者、封面、总集数都要解析出来；非合集响应返回 None。
    #[test]
    fn parses_douyin_mix_info() {
        let info = mix_info_from_value(&serde_json::json!({
            "mix_id": "7600294985053702190",
            "mix_name": "传奇剧场（剧情）",
            "desc": "一个男战士，一个女法师和一个女道士的故事",
            "author": {"nickname": "我是战魂"},
            "cover_url": {"url_list": ["https://example.com/cover.jpg"]},
            "statis": {"current_episode": 0, "updated_to_episode": 127}
        }))
        .expect("合集元信息应能解析");
        assert_eq!(info.id, "7600294985053702190");
        assert_eq!(info.name, "传奇剧场（剧情）");
        assert_eq!(info.author, "我是战魂");
        assert_eq!(info.cover.as_deref(), Some("https://example.com/cover.jpg"));
        assert_eq!(info.episode_count, Some(127));

        assert!(mix_info_from_value(&serde_json::json!({"status_code": 0})).is_none());
    }

    /// 页级集号映射既可能是 JSON 字符串，也可能已经是对象。
    #[test]
    fn parses_douyin_mix_page_episode_map() {
        let from_string = serde_json::json!({
            "item_id_to_episode": "{\"7604472777650785551\":1,\"7604854055151635731\":2}"
        });
        let map = mix_page_episode_map(&from_string);
        assert_eq!(map.get("7604472777650785551"), Some(&1));
        assert_eq!(map.get("7604854055151635731"), Some(&2));

        let from_object = serde_json::json!({"item_id_to_episode": {"7604472777650785551": 3}});
        assert_eq!(mix_page_episode_map(&from_object).get("7604472777650785551"), Some(&3));

        assert!(mix_page_episode_map(&serde_json::json!({})).is_empty());
    }

    #[tokio::test]
    async fn migrates_legacy_danmaku_ass_and_removes_json() {
        let root = std::env::temp_dir().join(format!("bili-sync-douyin-ass-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        tokio::fs::create_dir_all(&root).await.unwrap();
        let output = root.join("S01E01 - 测试.mp4");
        tokio::fs::write(&output, b"video").await.unwrap();
        tokio::fs::write(output.with_extension("ass"), b"legacy-ass")
            .await
            .unwrap();
        tokio::fs::write(output.with_extension("danmaku.json"), b"{}")
            .await
            .unwrap();

        super::migrate_douyin_sidecar_names(&output).await.unwrap();

        assert!(output.with_extension("zh-CN.default.ass").exists());
        assert!(!output.with_extension("ass").exists());
        assert!(!output.with_extension("danmaku.json").exists());
        let _ = tokio::fs::remove_dir_all(&root).await;
    }

    /// 实网验证（需要真实抖音登录状态，默认不跑）：
    /// `BILI_SYNC_TEST_DOUYIN_MIX_URL=<合集链接>`
    /// `cargo test -p bili_sync --bin bili-sync-rs douyin::tests::fetches_live_douyin_mix -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn fetches_live_douyin_mix() {
        let db = crate::database::setup_database().await;
        crate::config::init_config_with_database(db.clone())
            .await
            .expect("初始化配置失败");
        crate::credential_store::init(&db).await.expect("加载外部凭证失败");

        let url = std::env::var("BILI_SYNC_TEST_DOUYIN_MIX_URL").expect("需要设置 BILI_SYNC_TEST_DOUYIN_MIX_URL");
        let id = resolve_mix_id(&url).await.expect("合集链接应能解析出 id");
        let info = fetch_mix_detail(&id)
            .await
            .expect("合集详情接口应可用")
            .expect("应返回合集信息");
        println!(
            "合集：{}（{} 集）作者：{}",
            info.name,
            info.episode_count.unwrap_or(-1),
            info.author
        );

        let posts = fetch_source_posts("douyin_mix", &url, usize::MAX, None)
            .await
            .expect("合集作品应能拉取");
        println!(
            "拉到 {} 条，首条集号 {:?}，末条集号 {:?}",
            posts.len(),
            posts.first().and_then(|post| post.episode_number),
            posts.last().and_then(|post| post.episode_number)
        );
        // 「搜 UP → 选合集」这条入口：按昵称搜索作者再列其合集
        let catalog = fetch_user_mix_catalog("我是战魂")
            .await
            .expect("按 UP 昵称列合集应可用");
        println!("按昵称「我是战魂」搜到 {} 个合集", catalog.len());
        assert!(
            catalog
                .iter()
                .any(|item| item.channel_id.as_deref() == Some("7600294985053702190")),
            "搜索结果里应包含目标合集"
        );

        assert!(!posts.is_empty(), "合集作品不应为空");
        assert_eq!(
            posts.first().and_then(|post| post.episode_number),
            Some(1),
            "合集应按集号升序返回，首条为第 1 集"
        );
        // 平台给出的「已更新到第几集」是计数口径，不是作品条数：
        // 作者删过集数时会出现编号空洞（实测 127 集口径、实际 126 条）。
        assert!(
            posts
                .windows(2)
                .all(|pair| pair[0].episode_number < pair[1].episode_number),
            "合集集号必须严格递增"
        );
        if let Some(count) = info.episode_count {
            println!("平台口径 {count} 集，实际枚举 {} 条（允许编号空洞）", posts.len());
        }

        let detail = fetch_aweme_detail_for_source("douyin_mix", &url, &posts[0].id, None)
            .await
            .expect("合集作品详情应能解析");
        assert!(detail.get("video").is_some(), "详情应包含 video 节点（下载直链来源）");
    }

    #[tokio::test]
    #[ignore]
    async fn debug_probe_collections_abogus_url() {
        let mut pairs = common_query_pairs();
        pairs.extend([("cursor", "0".to_string()), ("count", "12".to_string())]);
        ensure_search_ms_token(false).await.unwrap();
        let cookies = cookie_values();
        pairs.push(("webid", stable_webid().await.unwrap()));
        if let Some(uifid) = cookies.get("UIFID").or_else(|| cookies.get("UIFID_TEMP")) {
            pairs.push(("uifid", uifid.clone()));
        }
        let verify_fp = stable_verify_fp().await.unwrap();
        pairs.push(("verifyFp", verify_fp.clone()));
        pairs.push(("fp", verify_fp));
        if let Some(ms_token) = cookies.get("msToken").cloned() {
            pairs.push(("msToken", ms_token));
        }
        let params = serde_urlencoded::to_string(&pairs).unwrap();
        let signature = douyin_sign::generate(&params);
        let mut url = reqwest::Url::parse_with_params(DOUYIN_COLLECTIONS_API, &pairs).unwrap();
        url.query_pairs_mut().append_pair("a_bogus", &signature);
        println!("PROBE_SIGN={}", signature);
        println!("PROBE_PARAMS={}", params);
        println!("PROBE_URL={}", url.as_str());
    }

    #[test]
    fn accepts_netscape_douyin_cookie() {
        let contents = "# Netscape HTTP Cookie File\n.douyin.com\tTRUE\t/\tTRUE\t0\tttwid\tvalue\n";
        assert!(is_netscape_douyin_cookie_file(contents));
    }

    #[test]
    fn classifies_douyin_risk_errors() {
        let risk_403 = anyhow::anyhow!("抖音 Web API 返回 HTTP 403 Forbidden");
        assert!(is_douyin_risk_error(&risk_403));
        let risk_429 = anyhow::anyhow!("抖音 Web API 返回 HTTP 429 Too Many Requests");
        assert!(is_douyin_risk_error(&risk_429));
        let risk_5xx = anyhow::anyhow!("抖音 Web API 返回 HTTP 503 Service Unavailable");
        assert!(is_douyin_risk_error(&risk_5xx));
        let unrelated = anyhow::anyhow!("网络连接失败");
        assert!(!is_douyin_risk_error(&unrelated));
    }

    #[test]
    fn builds_douyin_original_play_url_from_uri() {
        let url = douyin_original_url(&serde_json::json!({
            "play_addr": {"uri": "v2700fgi0000dbafjefog65itefi9evg"}
        }))
        .expect("应生成原画候选地址");
        let parsed = reqwest::Url::parse(&url).expect("候选地址应合法");
        assert_eq!(parsed.host_str(), Some("www.douyin.com"));
        assert_eq!(parsed.path(), "/aweme/v1/play/");
        let params = parsed.query_pairs().collect::<HashMap<_, _>>();
        assert_eq!(
            params.get("video_id").map(|value| value.as_ref()),
            Some("v2700fgi0000dbafjefog65itefi9evg")
        );
        assert_eq!(params.get("ratio").map(|value| value.as_ref()), Some("default"));
    }

    #[test]
    fn parses_douyin_original_probe_values() {
        assert_eq!(parse_content_range_total("bytes 0-0/40087514"), Some(40_087_514));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert!(
            (parse_ffprobe_fps(Some("186000000/9249743")).unwrap_or_default() - 20.108_666_802_958_74).abs() < 1e-9
        );
        assert_eq!(parse_ffprobe_fps(Some("60/1")), Some(60.0));
        assert_eq!(parse_ffprobe_fps(Some("0/0")), None);
        assert_eq!(parse_ffprobe_bitrate(Some("6830357")), Some(6830.357));
    }

    #[test]
    fn old_filter_config_defaults_to_prefer_douyin_original() {
        let filter: FilterOption = serde_json::from_value(serde_json::json!({
            "video_max_quality": "Quality8k",
            "video_min_quality": "Quality360p",
            "audio_max_quality": "QualityHiRES",
            "audio_min_quality": "Quality64k",
            "codecs": ["AVC", "HEV", "AV1"],
            "no_dolby_video": false,
            "no_dolby_audio": false,
            "no_hdr": false,
            "no_hires": false
        }))
        .expect("旧配置应可反序列化");
        assert!(filter.prefer_douyin_original, "旧配置缺字段时应保持原有原画探测行为");
    }

    #[test]
    fn douyin_source_can_disable_original_probe() {
        let mut source = sample_douyin_source();
        source.filter_option = Some(serde_json::json!({
            "video_max_quality": "Quality8k",
            "video_min_quality": "Quality360p",
            "audio_max_quality": "QualityHiRES",
            "audio_min_quality": "Quality64k",
            "codecs": ["AVC", "HEV", "AV1"],
            "no_dolby_video": false,
            "no_dolby_audio": false,
            "no_hdr": false,
            "no_hires": false,
            "prefer_douyin_original": false
        }));
        assert!(!douyin_original_preference(Some(&source)));
    }

    #[tokio::test]
    async fn disabled_douyin_original_switch_skips_probe_without_network() {
        let video = serde_json::json!({
            "play_addr": {"uri": "should-not-be-requested"}
        });
        let original = probe_douyin_original_format_candidate_if_enabled(&video, &[], false).await;
        assert!(original.is_none());
    }

    #[test]
    fn only_probes_original_when_it_can_beat_current_stream() {
        // 7698054262056552561：40MB 原画明显大于 3.98MB 转码，应探测。
        assert!(douyin_original_candidate_worth_probing(
            40_087_514,
            3_977_493,
            1080 * 1920,
            1080 * 1920,
        ));
        // 4K 作品的默认候选只有 720p、体积更小，不应探测后降级。
        assert!(!douyin_original_candidate_worth_probing(
            3_579_826,
            9_004_000,
            2160 * 3840,
            2160 * 3840,
        ));
        // 候选体积未变但详情标称原始分辨率更高，仍值得校验。
        assert!(douyin_original_candidate_worth_probing(
            9_000_000,
            9_000_000,
            4320 * 7680,
            2160 * 3840,
        ));
    }

    /// 实际网络探测回归（需要能访问抖音 CDN）：
    /// `cargo test -p bili_sync probes_real_douyin_original_candidate -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn probes_real_douyin_original_candidate() {
        let video = serde_json::json!({
            "width": 1080,
            "height": 1920,
            "duration": 46234,
            "play_addr": {"uri": "v2700fgi0000dbafjefog65itefi9evg"},
            "bit_rate": [{
                "gear_name": "normal_1080_0",
                "bit_rate": 688236,
                "FPS": 20,
                "play_addr": {
                    "width": 1080,
                    "height": 1920,
                    "data_size": 3977493,
                    "url_list": ["https://example.com/current.mp4"]
                }
            }]
        });
        let formats = video
            .get("bit_rate")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(native_format)
            .collect::<Vec<_>>();
        let original = probe_douyin_original_format_candidate(&video, &formats)
            .await
            .expect("应探测到高码率原画候选");
        assert!(original.is_original);
        assert_eq!(original.width, Some(1080));
        assert_eq!(original.height, Some(1920));
        assert!(original.tbr.unwrap_or_default() > 6000.0, "原画码率应显著高于 688kbps");
        assert_eq!(original.acodec.as_deref(), Some("aac"));
    }

    #[test]
    fn stops_pagination_when_page_fully_known() {
        fn post(id: &str) -> DouyinPost {
            DouyinPost {
                id: id.to_string(),
                url: format!("https://www.douyin.com/video/{id}"),
                title: String::new(),
                uploader: String::new(),
                author_uid: None,
                thumbnail: None,
                published_at: None,
                timestamp: None,
                duration_seconds: None,
                episode_number: None,
                digg_count: 0,
                is_image_post: false,
                is_story: false,
            }
        }
        let known: HashSet<String> = ["1", "2", "3"].into_iter().map(str::to_string).collect();
        assert!(all_posts_known(&[post("1"), post("2")], Some(&known)));
        assert!(!all_posts_known(&[post("9"), post("2")], Some(&known)));
        assert!(!all_posts_known(&[], Some(&known)));
        assert!(!all_posts_known(&[post("1")], None));
        assert!(!all_posts_known(&[post("1")], Some(&HashSet::new())));
    }

    #[test]
    fn parses_douyin_post() {
        let post = parse_post(&serde_json::json!({
            "aweme_id": "123",
            "desc": "测试",
            "create_time": 1700000000,
            "duration": 61500,
            "author": {"nickname": "作者", "uid": "987654321"},
            "video": {"cover": {"url_list": ["https://example.com/a.jpg"]}}
        }))
        .unwrap();
        assert_eq!(post.id, "123");
        assert_eq!(post.duration_seconds, Some(62));
        assert_eq!(post.uploader, "作者");
        assert_eq!(post.author_uid.as_deref(), Some("987654321"));
    }

    #[tokio::test]
    async fn story_author_uid_prefers_works_author_uid_without_network() {
        // 作品列表已带 author.uid 时不应再请求移动端用户资料接口（该接口 2026-12 起
        // 对部分账号返回 200 空 body，会导致每轮扫描都打「日常拉取失败」告警）。
        let uid = story_author_uid("MS4wLjABAAAAexample", Some("987654321"))
            .await
            .expect("应直接复用作品里的 author.uid");
        assert_eq!(uid, "987654321");
    }

    #[test]
    fn finds_complete_aweme_in_source_list() {
        let response = serde_json::json!({
            "aweme_list": [
                {"aweme_id": "100", "desc": "第一集"},
                {"aweme_id": "200", "desc": "目标剧集", "video": {"bit_rate": []}}
            ]
        });
        let items = response
            .get("aweme_list")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        let detail = find_aweme_in_items(&items, "200").expect("应找到目标剧集");
        assert_eq!(text(&detail, &["desc"]).as_deref(), Some("目标剧集"));
        assert!(detail.get("video").is_some());
        assert!(find_aweme_in_items(&items, "300").is_none());
    }

    #[test]
    fn parses_nested_user_search_results() {
        let response = serde_json::json!({
            "data": [{
                "user_list": [{
                    "user_info": {
                        "sec_uid": "MS4w.test",
                        "nickname": "测试作者",
                        "unique_id": "author-id"
                    }
                }]
            }]
        });
        let mut users = Vec::new();
        collect_user_infos(&response, &mut users);
        assert!(users
            .iter()
            .any(|user| text(user, &["sec_uid"]).as_deref() == Some("MS4w.test")));
    }

    #[test]
    fn parses_douyin_danmaku() {
        let item: DouyinDanmaku = serde_json::from_value(serde_json::json!({
            "danmaku_id": "7570519311301133093",
            "user_id": "2502937746111147",
            "offset_time": 447,
            "text": "欢迎回来",
            "digg_count": 7
        }))
        .unwrap();
        assert_eq!(item.offset_time, 447);
        assert_eq!(item.text, "欢迎回来");
    }

    #[test]
    fn extracts_aweme_id_from_supported_links() {
        assert_eq!(aweme_id("https://www.douyin.com/video/123456?from=web"), Some("123456"));
        assert_eq!(aweme_id("https://www.douyin.com/note/987654/"), Some("987654"));
        assert_eq!(aweme_id("https://www.douyin.com/video/not-an-id"), None);
    }

    #[test]
    fn parses_native_douyin_media_format() {
        let format = native_format(&serde_json::json!({
            "gear_name": "normal_1080_0",
            "bit_rate": 2500000,
            "is_h265": 0,
            "play_addr": {
                "width": 1080,
                "height": 1920,
                "url_list": ["https://example.com/main.mp4", "https://example.com/fallback.mp4"]
            }
        }))
        .expect("应解析出抖音原生媒体格式");
        assert_eq!(format.height, Some(1920));
        assert_eq!(format.vcodec.as_deref(), Some("h264"));
        assert_eq!(format.url.as_deref(), Some("https://example.com/main.mp4"));
        assert_eq!(format.fallback_urls, vec!["https://example.com/fallback.mp4"]);
    }

    #[test]
    fn unwraps_web_spade_content_key() {
        assert_eq!(
            unwrap_spade_key("lLwa92axG8pThwP6eoYr+mKDKv9TsgP4SYA1zX+CMc9/tjewsA==").unwrap(),
            "95e0fd079fae9d0c1ea6821ad517544c"
        );
    }

    #[test]
    fn parses_theater_cenc_dash_video_and_audio() {
        let formats = encrypted_dash_formats(&serde_json::json!({
            "dynamicVideo": {
                "dynamic_video_list": [{
                    "main_url": "https://example.com/video.mp4",
                    "definition": "1080p",
                    "vwidth": 1920,
                    "vheight": 1080,
                    "codec_type": "h264",
                    "encrypt": true,
                    "spade_a": "lLwa92axG8pThwP6eoYr+mKDKv9TsgP4SYA1zX+CMc9/tjewsA=="
                }],
                "dynamic_audio_list": [{
                    "main_url": "https://example.com/audio.m4a",
                    "bitrate": 128000,
                    "encrypt_info": {
                        "encrypt": true,
                        "spade_a": "lLwa92axG8pThwP6eoYr+mKDKv9TsgP4SYA1zX+CMc9/tjewsA=="
                    }
                }]
            }
        }))
        .unwrap();
        assert_eq!(formats.len(), 2);
        assert_eq!(formats[0].height, Some(1080));
        assert_eq!(formats[0].vcodec.as_deref(), Some("h264"));
        assert_eq!(formats[1].acodec.as_deref(), Some("aac"));
        assert!(formats
            .iter()
            .all(|format| format.decryption_key.as_deref() == Some("95e0fd079fae9d0c1ea6821ad517544c")));
    }
    #[test]
    fn detects_cenc_encrypted_media() {
        fn mp4_box(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
            let mut data = Vec::new();
            data.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
            data.extend_from_slice(box_type);
            data.extend_from_slice(payload);
            data
        }

        fn stsd_box(entry_type: &[u8; 4]) -> Vec<u8> {
            let mut payload = vec![0u8; 8]; // version/flags + entry_count=1
            payload[4..8].copy_from_slice(&1u32.to_be_bytes());
            payload.extend_from_slice(entry_type);
            mp4_box(b"stsd", &payload)
        }

        fn wrap_track(stbl_payload: Vec<u8>) -> Vec<u8> {
            mp4_box(
                b"moov",
                &mp4_box(
                    b"trak",
                    &mp4_box(b"mdia", &mp4_box(b"minf", &mp4_box(b"stbl", &stbl_payload))),
                ),
            )
        }

        fn temp_file(name: &str, contents: &[u8]) -> std::path::PathBuf {
            let mut path = std::env::temp_dir();
            path.push(format!("{}-{}-{}.mp4", name, std::process::id(), name.len()));
            std::fs::write(&path, contents).unwrap();
            path
        }

        // 免费视频：stsd 为 avc1/mp4a，无 senc/pssh。
        let clean = mp4_box(b"ftyp", b"isom");
        let clean_moov = wrap_track(stsd_box(b"avc1"));
        let clean_path = temp_file("douyin-clean", &[clean, clean_moov].concat());
        assert!(!detect_cenc_encrypted_media_file(&clean_path).unwrap());

        // 付费视频：stsd 为 encv 且带 senc 加密盒。
        let encrypted_moov = {
            let senc = mp4_box(b"senc", &[0u8; 8]);
            wrap_track([stsd_box(b"encv"), senc].concat())
        };
        let enc_path = temp_file("douyin-enc", &[mp4_box(b"ftyp", b"isom"), encrypted_moov].concat());
        assert!(detect_cenc_encrypted_media_file(&enc_path).unwrap());

        // 付费视频：仅有 senc 盒（无 stsd 采样项时）也应识别。
        let senc_only = mp4_box(
            b"moov",
            &mp4_box(
                b"trak",
                &mp4_box(
                    b"mdia",
                    &mp4_box(b"minf", &mp4_box(b"stbl", &mp4_box(b"senc", &[0u8; 8]))),
                ),
            ),
        );
        let senc_path = temp_file("douyin-senc", &[mp4_box(b"ftyp", b"isom"), senc_only].concat());
        assert!(detect_cenc_encrypted_media_file(&senc_path).unwrap());

        let _ = std::fs::remove_file(&clean_path);
        let _ = std::fs::remove_file(&enc_path);
        let _ = std::fs::remove_file(&senc_path);
    }

    /// 图集的段解析：视频片段取最高码率、图片段保持原图，视频段不挤掉图片编号。
    #[test]
    fn parses_mixed_image_post_segments() {
        // 真实图集作品的段结构（V I I I）：第一段是 live photo 视频片段，
        // 它的 url_list 为空，只有 video.bit_rate 里有 MP4 地址。
        let video_slide = serde_json::json!({
            "live_photo_type": 1,
            "url_list": [],
            "video": {
                "duration": 3967,
                "play_addr": {"url_list": ["https://example.com/fallback.mp4"]},
                "bit_rate": [
                    {"gear_name": "normal_540_0", "bit_rate": 900000, "play_addr": {"url_list": ["https://example.com/540.mp4"]}},
                    {"gear_name": "normal_720_0", "bit_rate": 1724019, "play_addr": {"url_list": ["https://example.com/720.mp4", "https://example.com/720-b.mp4"]}}
                ]
            }
        });
        let slide = image_slide(&video_slide).expect("视频片段应能解析");
        assert!(slide.is_video(), "带 video 的段应识别为视频片段");
        assert_eq!(slide.video_urls.len(), 2);
        assert_eq!(
            slide.video_urls[0], "https://example.com/720.mp4",
            "应优先取最高码率档位"
        );
        assert_eq!(slide.duration, Some(3.967));
        assert!(slide.image_urls.is_empty());

        let image_slide_value =
            image_slide(&serde_json::json!({"url_list": ["https://example.com/1.jpg"]})).expect("图片段应能解析");
        assert!(!image_slide_value.is_video());
        assert_eq!(
            image_slide_value.image_urls,
            vec!["https://example.com/1.jpg".to_string()]
        );

        let detail = serde_json::json!({
            "images": [
                video_slide,
                {"url_list": ["https://example.com/1.jpg"]},
                {"url_list": ["https://example.com/2.jpg"]},
                {"url_list": ["https://example.com/3.jpg"]}
            ]
        });
        let slides = detail
            .get("images")
            .and_then(serde_json::Value::as_array)
            .unwrap()
            .iter()
            .filter_map(image_slide)
            .collect::<Vec<_>>();
        let images = slides
            .iter()
            .filter(|slide| !slide.image_urls.is_empty())
            .map(|slide| slide.image_urls.clone())
            .collect::<Vec<_>>();
        assert_eq!(slides.len(), 4, "四段都应保留（含视频段）");
        assert_eq!(images.len(), 3, "原图只统计图片段");
        assert_eq!(slideshow_duration(&slides), Some(12.967), "时长应等于各段之和");
    }

    /// 分页落地规则：多段动态作品按 `-P01.mp4`… 编号，只有一个视频段时沿用作品名，
    /// 纯图片作品的路径不参与分页推导。
    #[test]
    fn image_post_page_paths_lists_video_pages_in_order() {
        let root = std::env::temp_dir().join(format!("bili-sync-image-post-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let stem = "20260101000000-7689447727160205745";
        std::fs::write(root.join(format!("{stem}.mp4")), b"merged").unwrap();
        std::fs::write(root.join(format!("{stem}-P01.mp4")), b"one").unwrap();
        std::fs::write(root.join(format!("{stem}-P02.mp4")), b"two").unwrap();
        std::fs::write(root.join(format!("{stem}-P10.mp4")), b"ten").unwrap();
        // 侧车文件与别的作品不能被当成同一篇作品的分页。
        std::fs::write(root.join(format!("{stem}-P03-thumb.jpg")), b"thumb").unwrap();
        std::fs::write(root.join("20260101000000-999-P01.mp4"), b"other").unwrap();

        let pages = image_post_page_paths(&root.join(format!("{stem}-P01.mp4")));
        let names = pages
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            vec![
                format!("{stem}-P01.mp4"),
                format!("{stem}-P02.mp4"),
                format!("{stem}-P10.mp4"),
            ],
            "分页应按编号升序、且只列同一篇作品的分页"
        );

        // 单页作品（普通视频、单段动态、纯图片幻灯片）原样返回。
        let single = root.join(format!("{stem}.mp4"));
        assert_eq!(image_post_page_paths(&single), vec![single.clone()]);
        assert_eq!(split_image_post_page_stem(stem), None);
        assert_eq!(split_image_post_page_stem("abc-P01"), Some(("abc", 1)));
        assert_eq!(split_image_post_page_stem("abc-P1x"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 全是视频片段的图集（有些作者整篇都是 live photo）不能被当成普通视频丢掉。
    #[test]
    fn keeps_slideshow_without_any_image_segment() {
        let detail = serde_json::json!({
            "images": [
                {"video": {"duration": 2000, "play_addr": {"url_list": ["https://example.com/1.mp4"]}}},
                {"video": {"duration": 3000, "play_addr": {"url_list": ["https://example.com/2.mp4"]}}}
            ]
        });
        let slides = detail
            .get("images")
            .and_then(serde_json::Value::as_array)
            .unwrap()
            .iter()
            .filter_map(image_slide)
            .collect::<Vec<_>>();
        assert_eq!(slides.len(), 2);
        assert!(slides.iter().all(|slide| slide.is_video()));
        assert_eq!(slideshow_duration(&slides), Some(5.0));
    }

    fn sample_douyin_source() -> youtube_source::Model {
        youtube_source::Model {
            id: 1,
            source_type: "douyin".to_string(),
            name: "测试抖音源".to_string(),
            url: "https://www.douyin.com/user/test".to_string(),
            path: std::env::temp_dir()
                .join("bili-sync-douyin-mixed-e2e")
                .display()
                .to_string(),
            enabled: true,
            audio_only: false,
            audio_only_m4a_only: false,
            flat_folder: false,
            generate_image_post_video: true,
            download_danmaku: false,
            download_subtitle: false,
            ai_subtitle_language: String::new(),
            ai_rename: false,
            ai_rename_video_prompt: String::new(),
            ai_rename_audio_prompt: String::new(),
            ai_rename_enable_multi_page: false,
            ai_rename_enable_collection: false,
            ai_rename_enable_bangumi: false,
            ai_rename_rename_parent_dir: false,
            filter_option: None,
            blacklist_keywords: None,
            whitelist_keywords: None,
            keyword_case_sensitive: false,
            min_duration_seconds: None,
            max_duration_seconds: None,
            published_after: None,
            published_before: None,
            selected_videos: None,
            selected_channels: None,
            known_video_ids: None,
            scan_deleted_videos: false,
            scan_deleted_videos_once: false,
            deleted_video_ids: None,
            last_scan_at: None,
            last_full_scan_at: None,
            created_at: "2026-01-01 00:00:00".to_string(),
        }
    }

    async fn probe_media_duration(path: &Path) -> f64 {
        let output = crate::utils::process::tokio_command(crate::downloader::resolve_media_tool_path("ffprobe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "default=nw=1:nk=1",
            ])
            .arg(path)
            .output()
            .await
            .expect("启动 ffprobe 失败");
        assert!(
            output.status.success(),
            "ffprobe 读取时长失败：{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .expect("解析 ffprobe 时长失败")
    }

    fn image_post_test_slide(image_urls: &[&str], video_urls: &[&str]) -> ExternalImageSlide {
        ExternalImageSlide {
            image_urls: image_urls.iter().map(|url| (*url).to_string()).collect(),
            video_urls: video_urls.iter().map(|url| (*url).to_string()).collect(),
            duration: None,
        }
    }

    fn image_post_test_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "bili-sync-image-post-dir-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).expect("创建临时目录");
        root
    }

    #[test]
    fn image_post_image_segment_count_ignores_video_segments() {
        let mixed = vec![
            image_post_test_slide(&["https://img/1.jpg"], &[]),
            image_post_test_slide(&["https://img/cover.jpg"], &["https://video/1.mp4"]),
            image_post_test_slide(&[], &["https://video/2.mp4"]),
        ];
        assert_eq!(image_post_image_segment_count(&mixed), 1);
        let video_only = vec![
            image_post_test_slide(&["https://img/cover.jpg"], &["https://video/1.mp4"]),
            image_post_test_slide(&[], &["https://video/2.mp4"]),
        ];
        assert_eq!(image_post_image_segment_count(&video_only), 0);
    }

    #[tokio::test]
    async fn prepare_image_post_image_dir_skips_pure_video_post() {
        let root = image_post_test_root("skip-video");
        let image_dir = root.join("20260925-7689-images");
        let segments = vec![
            image_post_test_slide(&["https://img/cover.jpg"], &["https://video/1.mp4"]),
            image_post_test_slide(&[], &["https://video/2.mp4"]),
        ];
        prepare_image_post_image_dir(&image_dir, &segments)
            .await
            .expect("准备图片目录失败");
        assert!(!image_dir.exists(), "纯视频段作品不应该创建 -images 目录");
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn prepare_image_post_image_dir_creates_dir_for_image_segments() {
        let root = image_post_test_root("create-images");
        let image_dir = root.join("20260925-7689-images");
        let segments = vec![
            image_post_test_slide(&["https://img/1.jpg"], &[]),
            image_post_test_slide(&[], &["https://video/1.mp4"]),
        ];
        prepare_image_post_image_dir(&image_dir, &segments)
            .await
            .expect("准备图片目录失败");
        assert!(image_dir.is_dir(), "有图片段时应创建 -images 目录");
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn remove_image_dir_if_empty_removes_empty_and_keeps_non_empty() {
        let root = image_post_test_root("remove-empty");
        let empty_dir = root.join("empty-images");
        tokio::fs::create_dir_all(&empty_dir).await.expect("创建空目录");
        remove_image_dir_if_empty(&empty_dir).await;
        assert!(!empty_dir.exists(), "空 -images 目录应被删除");

        let non_empty_dir = root.join("non-empty-images");
        tokio::fs::create_dir_all(&non_empty_dir).await.expect("创建非空目录");
        tokio::fs::write(non_empty_dir.join("01.jpg"), b"img")
            .await
            .expect("写入图片");
        remove_image_dir_if_empty(&non_empty_dir).await;
        assert!(non_empty_dir.is_dir(), "非空 -images 目录必须保留");
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn remove_image_dir_if_empty_ignores_missing_dir() {
        let root = image_post_test_root("missing");
        remove_image_dir_if_empty(&root.join("not-exists-images")).await;
        std::fs::remove_dir_all(&root).ok();
    }

    /// 真实链路测试的公共流程：解析作品 → 逐段下载 → 校验落地结构。
    ///
    /// 期待的结构：图片段落成 `<作品>-images/NN.jpg`；视频段各自成页，
    /// 多段时是 `<作品>-P01.mp4`…，只有一段时沿用作品名本身；纯图片作品
    /// 才合成一张幻灯片 MP4。
    async fn run_douyin_image_post_e2e(aweme_id: &str) -> (PathBuf, Vec<ExternalImageSlide>) {
        let db = crate::database::setup_database().await;
        crate::config::init_config_with_database(db.clone())
            .await
            .expect("初始化配置失败");
        crate::credential_store::init(&db).await.expect("加载外部凭证失败");

        let metadata = extract_metadata_native(aweme_id, None, None)
            .await
            .expect("抖音图集详情解析失败");
        let segments = metadata.slideshow_segments();
        println!(
            "段构成：{:?}",
            segments
                .iter()
                .map(|segment| (segment.is_video(), segment.duration))
                .collect::<Vec<_>>()
        );
        assert!(metadata.is_slideshow(), "图集作品应识别为幻灯片");
        assert!(!segments.is_empty(), "图集应解析出至少一段");
        assert_eq!(
            metadata.images.len(),
            segments.iter().filter(|segment| !segment.is_video()).count(),
            "原图列表只应包含图片段"
        );

        let output_dir = std::env::temp_dir().join(format!("bili-sync-douyin-image-e2e-{aweme_id}"));
        let _ = std::fs::remove_dir_all(&output_dir);
        std::fs::create_dir_all(&output_dir).expect("创建输出目录失败");
        let stem = format!("20260101000000-{aweme_id}");
        let output_path = output_dir.join(format!("{stem}.mp4"));
        let downloader = crate::unified_downloader::UnifiedDownloader::new_native(crate::bilibili::Client::new());
        let primary = download_image_post(
            &downloader,
            &metadata,
            &output_path,
            &FilterOption::default(),
            &sample_douyin_source(),
            None,
        )
        .await
        .expect("图集下载失败");

        let image_segments = segments.iter().filter(|segment| !segment.is_video()).count();
        let video_segments = segments.iter().filter(|segment| segment.is_video()).count();

        // 图片段：编号跟着作品内的段顺序，视频段不会挤掉后面图片段的编号。
        let image_dir = output_dir.join(format!("{stem}-images"));
        let expected_images = segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| !segment.is_video())
            .map(|(index, _)| format!("{:02}.jpg", index + 1))
            .collect::<Vec<_>>();
        let mut actual_images = std::fs::read_dir(&image_dir)
            .expect("读取原图目录失败")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        actual_images.sort();
        assert_eq!(actual_images.len(), image_segments, "原图数量应与图片段一致");
        assert_eq!(actual_images, expected_images, "原图应按段顺序编号");

        // 视频段：每一段都是一个独立视频，多段时按 -P01… 编号，绝不合并成一条。
        let expected_pages = (1..=video_segments)
            .map(|page| {
                if video_segments <= 1 {
                    output_path.clone()
                } else {
                    output_dir.join(format!("{stem}-P{page:02}.mp4"))
                }
            })
            .collect::<Vec<_>>();
        let expected_primary = expected_pages.first().cloned().unwrap_or_else(|| output_path.clone());
        assert_eq!(primary, expected_primary, "应返回第一个分页作为主文件");
        assert_eq!(
            crate::douyin::image_post_page_paths(&primary).len(),
            video_segments.max(1),
            "分页数量应等于视频段数量"
        );
        for page in &expected_pages {
            let size = std::fs::metadata(page)
                .unwrap_or_else(|error| panic!("分页文件缺失 {}: {error}", page.display()))
                .len();
            assert!(size > 10_000, "分页文件过小：{}（{size} 字节）", page.display());
            let duration = probe_media_duration(page).await;
            assert!(duration > 0.0, "分页应可播放：{}", page.display());
        }
        if video_segments >= 2 {
            assert!(
                !output_path.exists(),
                "多段动态不应再留下合并视频：{}",
                output_path.display()
            );
        }

        // 纯图片作品仍然保留一张可播放的幻灯片，时长等于各张图的展示时长之和。
        if video_segments == 0 {
            let duration = probe_media_duration(&output_path).await;
            let expected = slideshow_duration(&segments).expect("各段都应有时长");
            println!("幻灯片时长 {duration:.2}s，按段计算 {expected:.2}s");
            assert!(
                (duration - expected).abs() < 1.0,
                "幻灯片时长应等于各段之和：{duration:.2}s vs {expected:.2}s"
            );
        }

        // 目录里不能留下中转文件。
        for path in std::fs::read_dir(&output_dir).expect("读取输出目录失败").flatten() {
            let name = path.file_name().to_string_lossy().to_string();
            assert!(
                !name.ends_with(".download") && !name.ends_with(".segment.mp4"),
                "不该残留中转文件：{name}"
            );
        }
        for entry in std::fs::read_dir(&image_dir).expect("读取图片目录失败").flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            assert!(
                !name.ends_with(".download") && !name.ends_with(".mp4"),
                "原图目录里不该再有视频片段或中转文件：{name}"
            );
        }

        // 前端显示依据：原图与分页分别用于「查看图片」和逐段播放。
        let local = crate::youtube::image_post_local_files(&primary);
        assert_eq!(local.images.len(), image_segments, "原图列表应与图片段数量一致");
        assert_eq!(
            local.images.is_empty() && video_segments > 0,
            segments.iter().all(|segment| segment.is_video()),
            "纯视频段图集应被识别为「视频段作品且没有原图」"
        );

        (primary, segments)
    }

    /// 真实链路测试（默认 ignore）：图片段与视频片段混排的抖音图集，
    /// 视频段必须按顺序合成进去，不能像以前那样整段丢失。
    ///
    /// 用法：`BILI_SYNC_CONFIG_DIR=<含抖音凭证的配置目录>`
    /// `BILI_SYNC_TEST_DOUYIN_MIXED_AWEME_ID=<作品ID>`
    /// `cargo test -p bili_sync --bin bili-sync-rs downloads_mixed_douyin_image_post -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "需要真实抖音登录凭证、网络与 ffmpeg"]
    async fn downloads_mixed_douyin_image_post() {
        let aweme_id = std::env::var("BILI_SYNC_TEST_DOUYIN_MIXED_AWEME_ID")
            .expect("需要设置 BILI_SYNC_TEST_DOUYIN_MIXED_AWEME_ID");
        let (_, segments) = run_douyin_image_post_e2e(&aweme_id).await;
        assert!(segments.iter().any(|segment| segment.is_video()), "应解析出视频片段");
        assert!(segments.iter().any(|segment| !segment.is_video()), "应解析出图片段");
    }

    /// 真实链路测试（默认 ignore）：纯图片图集与「整篇都是 live photo」的图集
    /// 都要能正常合成（回归覆盖：以前后者会被当成普通视频丢掉）。
    ///
    /// 用法：`BILI_SYNC_TEST_DOUYIN_IMAGE_AWEME_ID=<作品ID>`（配合上面同样的环境变量）
    #[tokio::test]
    #[ignore = "需要真实抖音登录凭证、网络与 ffmpeg"]
    async fn downloads_douyin_image_post_segments() {
        let aweme_id = std::env::var("BILI_SYNC_TEST_DOUYIN_IMAGE_AWEME_ID")
            .expect("需要设置 BILI_SYNC_TEST_DOUYIN_IMAGE_AWEME_ID");
        let (output_path, segments) = run_douyin_image_post_e2e(&aweme_id).await;
        println!(
            "{} 合成完成：{} 段，视频段 {} 段，输出 {}",
            aweme_id,
            segments.len(),
            segments.iter().filter(|segment| segment.is_video()).count(),
            output_path.display()
        );
    }
    #[test]
    fn image_post_staging_work_dir_follows_shared_hash_rule() {
        let final_path = Path::new("/library/抖音/20260925-7689.mp4");
        let staging_root = Path::new("/staging");
        let work_dir = image_post_staging_work_dir(final_path, Some(staging_root)).expect("应能派生暂存目录");

        assert_eq!(
            work_dir,
            staging_root.join(crate::workflow::staging_work_dir_name(final_path))
        );
        assert_eq!(work_dir.parent(), Some(staging_root));
        assert_eq!(image_post_staging_work_dir(final_path, None), None);
    }

    #[test]
    fn image_post_work_file_maps_into_staging_dir_only_when_enabled() {
        let parent = Path::new("/library/抖音");
        let final_file = parent.join("20260925-7689-images").join("01.jpg");
        assert_eq!(image_post_work_file(&final_file, parent, parent), final_file);

        let work_parent = Path::new("/staging/hash");
        assert_eq!(
            image_post_work_file(&final_file, parent, work_parent),
            work_parent.join("01.jpg")
        );
    }

    #[tokio::test]
    async fn commit_image_post_staging_moves_images_and_pages() {
        let root = std::env::temp_dir().join(format!("bili-sync-image-post-staging-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        let work_image_dir = root.join("staging").join("hash").join("20260925-7689-images");
        tokio::fs::create_dir_all(&work_image_dir)
            .await
            .expect("创建暂存图片目录");
        tokio::fs::write(work_image_dir.join("01.jpg"), b"img")
            .await
            .expect("写入暂存图片");
        let work_page = root.join("staging").join("hash").join("20260925-7689-P01.mp4");
        tokio::fs::write(&work_page, b"page").await.expect("写入暂存分页");
        let final_image_dir = root.join("library").join("20260925-7689-images");
        let final_page = root.join("library").join("20260925-7689-P01.mp4");

        commit_image_post_staging(
            "抖音",
            &work_image_dir,
            &final_image_dir,
            &[(work_page.clone(), final_page.clone())],
        )
        .await
        .expect("提交图集暂存");

        assert_eq!(
            tokio::fs::read(final_image_dir.join("01.jpg")).await.expect("读取图片"),
            b"img".to_vec()
        );
        assert_eq!(tokio::fs::read(&final_page).await.expect("读取分页"), b"page".to_vec());
        assert!(!work_page.exists(), "暂存分页应被搬走");

        let _ = tokio::fs::remove_dir_all(&root).await;
    }

    #[test]
    fn encrypted_dash_formats_treats_empty_video_model_as_no_data() {
        for value in [
            serde_json::json!(""),
            serde_json::json!("   "),
            serde_json::Value::Null,
            serde_json::json!({}),
            serde_json::json!([]),
        ] {
            let formats = super::encrypted_dash_formats(&value).expect("空 video_model 应视为没有数据");
            assert!(formats.is_empty(), "空 video_model 不应产生任何格式: {value}");
        }
    }

    #[test]
    fn video_model_empty_falls_back_to_play_addr() {
        let video = serde_json::json!({
            "video_model": "",
            "play_addr": {"url_list": ["https://example.com/x.mp4"]},
            "width": 1080,
            "height": 1920,
            "duration": 10000
        });
        let mut formats = Vec::new();
        assert!(
            super::resolve_video_model_formats(&video, &mut formats).is_none(),
            "空 video_model 不应产生错误"
        );
        assert!(formats.is_empty(), "空 video_model 不应产生格式");
        assert!(
            super::push_play_addr_format(&video, &mut formats),
            "应从 play_addr 得到兜底格式"
        );
        assert_eq!(formats.len(), 1);
        assert_eq!(formats[0].url.as_deref(), Some("https://example.com/x.mp4"));
    }

    #[test]
    fn expired_login_jar_reports_expiry_date() {
        let jar = "# Netscape HTTP Cookie File\n.douyin.com\tTRUE\t/\tTRUE\t1600000000\tsessionid\tabc\n";
        let hint = super::douyin_login_expiry_hint_from_jar(jar).expect("过期会话应给出提示");
        assert!(hint.contains("2020-09-13"), "提示应带过期日期: {hint}");
        assert!(hint.contains("重新导入抖音 Cookie"), "提示应告诉用户怎么修: {hint}");
    }

    #[test]
    fn fresh_login_jar_has_no_expiry_hint() {
        let jar = "# Netscape HTTP Cookie File\n.douyin.com\tTRUE\t/\tTRUE\t4000000000\tsessionid\tabc\n";
        assert!(
            super::douyin_login_expiry_hint_from_jar(jar).is_none(),
            "未过期不应给提示"
        );
        assert!(
            super::douyin_login_expiry_hint_from_jar("not a cookie jar").is_none(),
            "解析不出会话 Cookie 时不应给提示"
        );
    }

    fn test_douyin_media_video(duration: i64, playable_url: Option<&str>) -> serde_json::Value {
        match playable_url {
            Some(url) => serde_json::json!({
                "duration": duration,
                "play_addr": {"uri": "v0d00fg10000", "url_list": [url]},
                "bit_rate": [{"play_addr": {"url_list": [url]}}],
            }),
            None => serde_json::json!({
                "duration": duration,
                "play_addr": {"uri": "v0d00fg10000", "url_list": []},
                "bit_rate": [{"play_addr": {"url_list": []}}],
            }),
        }
    }

    fn test_douyin_item(
        aweme_id: &str,
        desc: &str,
        music_id: &str,
        duration: i64,
        playable_url: Option<&str>,
        story: bool,
    ) -> serde_json::Value {
        let aweme_type = if story { 109 } else { 0 };
        serde_json::json!({
            "aweme_id": aweme_id,
            "desc": desc,
            "aweme_type": aweme_type,
            "is_story": story,
            "music": {"id": music_id},
            "video": test_douyin_media_video(duration, playable_url),
        })
    }

    #[test]
    fn douyin_item_has_playable_media_detects_direct_and_bit_rate_urls() {
        let play_addr = serde_json::json!({
            "video": {"play_addr": {"uri": "v0d00", "url_list": ["https://example.com/a.mp4"]}}
        });
        assert!(super::douyin_item_has_playable_media(&play_addr));
        let bit_rate = serde_json::json!({
            "video": {
                "play_addr": {"uri": "v0d00", "url_list": []},
                "bit_rate": [{"play_addr": {"url_list": ["https://example.com/b.mp4"]}}]
            }
        });
        assert!(super::douyin_item_has_playable_media(&bit_rate));
        let h264 = serde_json::json!({
            "video": {
                "play_addr": {"uri": "v0d00", "url_list": []},
                "play_addr_h264": {"url_list": ["https://example.com/c.mp4"]}
            }
        });
        assert!(super::douyin_item_has_playable_media(&h264));
        let uri_only = test_douyin_item("1", "只有 uri", "2", 1000, None, true);
        assert!(!super::douyin_item_has_playable_media(&uri_only));
        assert!(!super::douyin_item_has_playable_media(
            &serde_json::json!({"aweme_id": "1"})
        ));
    }

    #[test]
    fn douyin_story_media_twin_matches_duration_and_music() {
        let story = test_douyin_item(
            "7709010759556768881",
            "日常标题",
            "7708616590141328137",
            362150,
            None,
            true,
        );
        let twin = test_douyin_item(
            "7708616425019034899",
            "普通投稿",
            "7708616590141328137",
            362150,
            Some("https://example.com/twin.mp4"),
            false,
        );
        let unrelated = test_douyin_item("1", "无关", "2", 1000, Some("https://example.com/x.mp4"), false);
        let items = vec![story.clone(), twin, unrelated];
        let found = super::find_douyin_story_media_twin(&items, &story).expect("应匹配到普通投稿");
        assert_eq!(
            super::text(&found, &["aweme_id"]).as_deref(),
            Some("7708616425019034899")
        );
        assert!(super::douyin_item_has_playable_media(&found));
    }

    #[test]
    fn douyin_story_media_twin_rejects_mismatched_duration_or_music() {
        let story = test_douyin_item("7707880140633986993", "日常", "7707651983979105039", 270806, None, true);
        let wrong_duration = test_douyin_item(
            "2",
            "时长不同",
            "7707651983979105039",
            270807,
            Some("https://example.com/2.mp4"),
            false,
        );
        let wrong_music = test_douyin_item("3", "配乐不同", "999", 270806, Some("https://example.com/3.mp4"), false);
        let items = vec![story.clone(), wrong_duration, wrong_music];
        assert!(super::find_douyin_story_media_twin(&items, &story).is_none());
    }

    #[test]
    fn douyin_story_media_twin_gives_up_on_ambiguous_candidates() {
        let story = test_douyin_item("4", "日常", "777", 1000, None, true);
        let first = test_douyin_item("5", "投稿A", "777", 1000, Some("https://example.com/5.mp4"), false);
        let second = test_douyin_item("6", "投稿B", "777", 1000, Some("https://example.com/6.mp4"), false);
        let items = vec![story.clone(), first, second];
        assert!(
            super::find_douyin_story_media_twin(&items, &story).is_none(),
            "多个候选且 desc 都不同时应放弃匹配"
        );

        let mut story_with_desc = story;
        story_with_desc["desc"] = serde_json::json!("投稿B");
        let found = super::find_douyin_story_media_twin(&items, &story_with_desc).expect("desc 唯一时应命中");
        assert_eq!(super::text(&found, &["aweme_id"]).as_deref(), Some("6"));
    }

    #[test]
    fn douyin_story_media_twin_ignores_story_item_with_direct_link() {
        let story = test_douyin_item("7", "日常", "888", 1000, None, true);
        let story_with_link = test_douyin_item("7", "日常", "888", 1000, Some("https://example.com/7.mp4"), true);
        let items = vec![story.clone(), story_with_link];
        assert!(
            super::find_douyin_story_media_twin(&items, &story).is_none(),
            "普通投稿候选不应包含「日常」条目本身"
        );
    }

    #[test]
    fn douyin_item_has_playable_media_counts_embedded_origin() {
        let mut story = test_douyin_item("1", "日常", "2", 1000, None, true);
        assert!(!super::douyin_item_has_playable_media(&story));
        story["share_post_origin_item"] =
            test_douyin_item("3", "原始投稿", "2", 1000, Some("https://example.com/o.mp4"), false);
        assert!(super::douyin_item_has_playable_media(&story));
        assert!(super::douyin_share_post_origin_item(&story).is_some());
        story["share_post_origin_item"] = serde_json::json!("not an object");
        assert!(super::douyin_share_post_origin_item(&story).is_none());
        assert!(!super::douyin_item_has_playable_media(&story));
    }

    #[test]
    fn douyin_detail_with_embedded_media_returns_origin_video_without_list() {
        let mut detail = test_douyin_item("7709010759556768881", "", "7708616590141328137", 362150, None, true);
        detail["share_post_origin_item"] = test_douyin_item(
            "7708616425019034899",
            "原始投稿标题",
            "7708616590141328137",
            362150,
            Some("https://example.com/origin.mp4"),
            false,
        );
        let resolved =
            super::douyin_detail_with_embedded_media(&detail).expect("详情内嵌原始投稿应直接命中，不需要再拉列表");
        assert_eq!(
            super::text(&resolved, &["aweme_id"]).as_deref(),
            Some("7709010759556768881"),
            "「日常」条目自己的 aweme_id 必须保留"
        );
        assert_eq!(
            super::text(&resolved, &["desc"]).as_deref(),
            Some("原始投稿标题"),
            "原标题为空时用原始投稿的 desc 补全"
        );
        let urls = resolved
            .pointer("/video/play_addr/url_list")
            .and_then(serde_json::Value::as_array)
            .expect("应带上原始投稿的播放地址");
        assert_eq!(
            urls.first().and_then(serde_json::Value::as_str),
            Some("https://example.com/origin.mp4")
        );
    }

    #[test]
    fn douyin_list_item_prefers_embedded_origin_over_heuristic_twin() {
        let mut story = test_douyin_item("10", "日常", "999", 1000, None, true);
        story["share_post_origin_item"] = test_douyin_item(
            "11",
            "原始投稿",
            "999",
            1000,
            Some("https://example.com/origin.mp4"),
            false,
        );
        let twin = test_douyin_item(
            "12",
            "普通投稿",
            "999",
            1000,
            Some("https://example.com/twin.mp4"),
            false,
        );
        let items = vec![story.clone(), twin];
        let resolved = super::douyin_list_item_with_media(&story, &items);
        let urls = resolved
            .pointer("/video/play_addr/url_list")
            .and_then(serde_json::Value::as_array)
            .expect("应优先用内嵌原始投稿的播放地址");
        assert_eq!(
            urls.first().and_then(serde_json::Value::as_str),
            Some("https://example.com/origin.mp4")
        );
    }

    #[test]
    fn douyin_list_item_falls_back_to_heuristic_when_origin_has_no_media() {
        let mut story = test_douyin_item("13", "日常", "888", 1000, None, true);
        story["share_post_origin_item"] = test_douyin_item("14", "原始投稿(无地址)", "888", 1000, None, false);
        let twin = test_douyin_item(
            "15",
            "普通投稿",
            "888",
            1000,
            Some("https://example.com/twin.mp4"),
            false,
        );
        let items = vec![story.clone(), twin];
        let resolved = super::douyin_list_item_with_media(&story, &items);
        let urls = resolved
            .pointer("/video/play_addr/url_list")
            .and_then(serde_json::Value::as_array)
            .expect("内嵌投稿不可用时应回落到启发式匹配");
        assert_eq!(
            urls.first().and_then(serde_json::Value::as_str),
            Some("https://example.com/twin.mp4")
        );
    }

    #[test]
    fn douyin_list_item_keeps_original_when_nothing_matches() {
        let story = test_douyin_item("16", "日常", "777", 1000, None, true);
        let resolved = super::douyin_list_item_with_media(&story, std::slice::from_ref(&story));
        assert_eq!(resolved, story);
    }

    #[test]
    fn invalid_video_model_keeps_error_when_play_addr_missing() {
        let video = serde_json::json!({"video_model": "{", "width": 1080, "height": 1920});
        let mut formats = Vec::new();
        let error = super::resolve_video_model_formats(&video, &mut formats).expect("非法 JSON 应保留原始错误");
        assert!(
            error.to_string().contains("解析抖音放映厅 video_model 失败"),
            "原始错误原因不应被吞掉: {error:#}"
        );
        assert!(
            !super::push_play_addr_format(&video, &mut formats),
            "没有 play_addr 时不应产生格式"
        );
        assert!(formats.is_empty());
    }

    #[test]
    fn douyin_detail_empty_error_points_to_deleted_work_when_login_valid() {
        let message = super::douyin_detail_empty_error(true);
        assert!(
            message.contains("作品可能已被作者删除或设为私密"),
            "登录正常时应提示作品已删除/私密: {message}"
        );
        assert!(
            !message.contains("重新导入"),
            "登录正常时不应再提示重导 Cookie: {message}"
        );
    }

    #[test]
    fn douyin_detail_empty_error_keeps_cookie_hint_when_login_unclear() {
        let message = super::douyin_detail_empty_error(false);
        assert!(
            message.contains("重新导入电脑浏览器刚导出的抖音 Cookie"),
            "登录异常时应保留重导 Cookie 提示: {message}"
        );
        assert!(!message.contains("作者删除"), "登录异常时不应断言作品已删除: {message}");
    }

    #[test]
    fn unavailable_work_error_matches_deleted_or_private_work() {
        let message = super::douyin_detail_empty_error(true);
        assert!(super::is_unavailable_work_error(&message));
        assert!(super::is_unavailable_work_error(
            "抖音原生详情接口失败：抖音作品详情为空：登录状态正常，作品可能已被作者删除或设为私密"
        ));
    }

    #[test]
    fn unavailable_work_error_ignores_cookie_and_network_errors() {
        assert!(!super::is_unavailable_work_error(
            "抖音 Cookie 已失效或不完整，请在登录抖音的同一浏览器配置中重新传输登录状态"
        ));
        assert!(!super::is_unavailable_work_error("访问抖音接口超时"));
        assert!(!super::is_unavailable_work_error(""));
    }

    #[test]
    fn manual_import_path_still_clears_douyin_credentials() {
        let source = include_str!("douyin.rs");
        // 只统计生产代码：include_str! 会把本测试模块也算进来，测试里的字面量会多算一次。
        let prod = source.split("\n#[cfg(test)]\nmod tests").next().unwrap_or(source);
        let call = "clear_douyin_login_state().await";
        assert_eq!(
            prod.matches(call).count(),
            1,
            "自动路径不应清理抖音凭证，只有用户主动导入时才允许清理"
        );
        let import_at = prod
            .find("pub async fn import_douyin_cookie_file")
            .expect("导入函数应存在");
        let clear_at = prod.find(call).expect("导入路径应保留清理调用");
        assert!(clear_at > import_at, "清理调用必须位于用户主动导入路径内");
    }

    #[test]
    fn empty_signed_response_error_matches_full_chain() {
        let error = anyhow::anyhow!("抖音作品详情接口 返回空响应：签名已通过但未返回数据，通常是登录 Cookie 不完整");
        let chain = format!("抖音原生详情接口失败：{error:#}");
        assert!(
            super::is_empty_signed_response_error(&chain),
            "应命中完整错误链：{chain}"
        );
    }

    #[test]
    fn empty_signed_response_error_ignores_other_errors() {
        for message in [
            "抖音作品详情为空：登录状态正常，作品可能已被作者删除或设为私密",
            "抖音作品详情接口返回错误 403：访问被拒绝",
            "访问抖音详情接口超时",
            "",
        ] {
            assert!(
                !super::is_empty_signed_response_error(message),
                "不应把其它错误当成空响应：{message}"
            );
        }
    }

    #[test]
    fn empty_detail_classification_separates_risk_control_from_unavailable() {
        use super::{classify_douyin_unavailable, DouyinEmptyAction};
        assert_eq!(
            classify_douyin_unavailable(Some(true)),
            DouyinEmptyAction::Unavailable,
            "对照作品可读时才按不可访问上报"
        );
        assert_eq!(
            classify_douyin_unavailable(Some(false)),
            DouyinEmptyAction::RiskControl,
            "对照作品也解析不到应判为疑似风控，而不是作品已删除"
        );
        assert_eq!(
            classify_douyin_unavailable(None),
            DouyinEmptyAction::OriginalError,
            "没有对照作品时保守处理，保留重试"
        );
    }

    #[test]
    fn risk_control_error_is_distinguishable_from_unavailable() {
        let risk_message = super::DOUYIN_RISK_CONTROL_MESSAGE;
        assert!(
            risk_message.contains("疑似账号或出口 IP 被风控"),
            "风控文案要能一眼看出是风控：{risk_message}"
        );
        assert!(
            super::is_douyin_risk_control_error(risk_message),
            "风控判定函数应命中风控文案"
        );
        assert!(
            !super::is_unavailable_work_error(risk_message),
            "风控不能被当成「已删除」"
        );
        let deleted_message = super::douyin_detail_empty_error(true);
        assert!(
            !super::is_douyin_risk_control_error(&deleted_message),
            "已删除文案不能被判成风控：{deleted_message}"
        );
        assert!(!super::is_douyin_risk_control_error("访问抖音接口超时"));
        assert!(!super::is_douyin_risk_control_error(""));
    }

    #[test]
    fn skip_ytdlp_fallback_only_for_terminal_errors() {
        assert!(
            super::should_skip_douyin_ytdlp_fallback(super::DOUYIN_RISK_CONTROL_MESSAGE),
            "疑似风控不应再走 yt-dlp 回退"
        );
        assert!(
            super::should_skip_douyin_ytdlp_fallback(&super::douyin_detail_empty_error(true)),
            "已删除/私密不应再走 yt-dlp 回退"
        );
        assert!(
            !super::should_skip_douyin_ytdlp_fallback("抖音原生详情接口失败：CENC 加密 DASH"),
            "CENC 走另一条早退分支，语义上不算「已定性」，这里返回 false 即可"
        );
        assert!(!super::should_skip_douyin_ytdlp_fallback("访问抖音接口超时"));
        assert!(!super::should_skip_douyin_ytdlp_fallback(""));
    }

    #[test]
    fn extract_metadata_skips_ytdlp_before_calling_it() {
        let source = include_str!("douyin.rs");
        let prod = source.split("\n#[cfg(test)]\nmod tests").next().unwrap_or(source);
        let skip_at = prod
            .find("should_skip_douyin_ytdlp_fallback(&native_text)")
            .expect("extract_metadata 里应先调用 should_skip_douyin_ytdlp_fallback");
        let ytdlp_at = prod
            .find("extract_ytdlp_metadata(&url")
            .expect("extract_metadata 里应有 yt-dlp 回退调用");
        assert!(
            skip_at < ytdlp_at,
            "必须先判定「已删除/风控」再决定是否调用 yt-dlp，否则终端错误仍会多打一条 WARN"
        );
    }

    #[test]
    fn unavailable_detail_message_keeps_deleted_or_private_phrase() {
        let message = super::douyin_detail_empty_error(true);
        assert!(
            super::is_unavailable_work_error(&message),
            "永久失败判定短语必须保留：{message}"
        );
        assert!(message.contains("稍后重置重试"), "应给出可操作提示：{message}");
        assert!(!super::is_unavailable_work_error(&super::douyin_detail_empty_error(
            false
        )));
    }
}
