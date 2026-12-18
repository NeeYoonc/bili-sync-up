use std::sync::Arc;

use anyhow::{Context, Result};
use axum::extract::{Path, Request};
use axum::http::{header, HeaderValue, Method, Uri};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{middleware, Extension, Router, ServiceExt};
use reqwest::StatusCode;
use rust_embed::Embed;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use tracing::{debug, error, info, warn};
use utoipa::OpenApi;
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::api::auth;

/// 浏览器扩展「外部平台登录助手」（chrome-extension:// 源）跨域调用本服务时的 CORS 处理。
///
/// 扩展在未授予 localhost host 权限时会先发 OPTIONS 预检（携带 Authorization 头），
/// 若服务端不返回 CORS 头，浏览器会以 "Failed to fetch" 直接中断请求。这里统一：
///  - 放行 OPTIONS 预检（204 + CORS 头，不经过认证中间件）；
///  - 给所有响应附加 Access-Control-Allow-Origin 等头，保证扩展可直接跨域传输登录状态。
pub(crate) async fn cors_middleware(
    request: Request,
    next: middleware::Next,
) -> Result<axum::response::Response, StatusCode> {
    let is_preflight =
        request.method() == Method::OPTIONS && request.headers().contains_key(header::ACCESS_CONTROL_REQUEST_METHOD);
    if is_preflight {
        let mut response = axum::response::Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(axum::body::Body::empty())
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type"),
        );
        headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("86400"));
        return Ok(response);
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Disposition"),
    );
    Ok(response)
}
use crate::api::handler::{
    add_video_source,
    ai_rename_history,
    batch_update_config_internal,
    cancel_queue_task,
    check_initial_setup,
    cleanup_staging_residue,
    clear_ai_rename_cache,
    clear_ai_rename_cache_for_source,
    clear_credential,
    clear_douyin_credentials,
    clear_tiktok_credentials,
    clear_youtube_credentials,
    delete_video,
    delete_video_source,
    download_log_file,
    generate_qr_code,
    get_bangumi_seasons,
    get_bangumi_sources_for_merge,
    get_beta_image_update_status,
    get_config,
    get_config_history,
    // 新增配置管理API
    get_config_item,
    get_config_migration_status,
    get_current_user,
    get_dashboard_data,
    get_database_backups,
    get_database_status,
    get_downloads_progress,
    get_hot_reload_status,
    get_latest_ingests,
    get_log_files,
    get_logs,
    get_manga_chapter,
    get_manga_comic,
    get_manga_page,
    get_manga_search,
    get_notification_config,
    get_notification_status,
    get_pugv_up_courses,
    get_queue_status,
    get_recent_ingests,
    get_submission_videos,
    get_subscribed_collections,
    get_task_control_status,
    get_user_collections,
    get_user_favorites,
    get_user_favorites_by_uid,
    get_user_followings,
    get_video,
    get_video_bvid,
    get_video_local_cover,
    get_video_local_image,
    get_video_play_info,
    get_video_source_keyword_filters,
    get_video_sources,
    get_videos,
    migrate_config_schema,
    pause_scanning_endpoint,
    poll_qr_status,
    preview_filename_templates,
    proxy_image,
    proxy_video_stream,
    refresh_page_danmaku,
    refresh_scanning_endpoint,
    refresh_video_danmaku,
    reload_config,
    reload_config_new_internal,
    reset_all_videos,
    reset_specific_tasks,
    reset_video,
    reset_video_source_path,
    restore_database,
    restore_database_upload,
    resume_scanning_endpoint,
    retry_charge_videos_for_source,
    run_database_maintenance,
    search_bilibili,
    setup_auth_token,
    stream_logs,
    stream_queue_status,
    stream_video_sources,
    stream_videos,
    test_credential_refresh,
    test_notification_handler,
    test_proxy_handler,
    test_risk_control_handler,
    update_config,
    update_config_item_internal,
    update_credential,
    update_notification_config,
    update_submission_selected_videos,
    update_video_source_download_options,
    update_video_source_enabled,
    update_video_source_keyword_filters,
    update_video_source_scan_deleted,
    update_video_source_scan_deleted_once,
    update_video_status,
    validate_config,
    validate_favorite,
    validate_regex_pattern,
    ApiDoc,
};
use crate::api::request::{BatchUpdateConfigRequest, UpdateConfigItemRequest};
use crate::api::video_stream::stream_video;
use crate::api::wrapper::ApiResponse;
use crate::api::ws;
use crate::bilibili::{get_captcha_info, serve_captcha_page, submit_captcha_result};
use crate::douyin::{
    douyin_status, get_douyin_catalog, get_douyin_followings, get_douyin_source_videos, import_douyin_cookie_file,
    search_douyin,
};
use crate::tiktok::{
    create_tiktok_source, delete_tiktok_source, get_tiktok_followings, get_tiktok_playlists, get_tiktok_source_videos,
    get_tiktok_sources, import_tiktok_cookie_file, search_tiktok, tiktok_secuid_status, tiktok_status,
    update_tiktok_secuid, update_tiktok_source, update_tiktok_source_enabled,
};
use crate::utils::model::queue_missing_video_file_size_backfill;
use crate::youtube::{
    check_youtube_session, create_douyin_source, create_youtube_source_checked, delete_douyin_source,
    delete_youtube_source_checked, get_douyin_queue_status, get_douyin_sources, get_douyin_videos,
    get_youtube_channel_playlists, get_youtube_my_playlists, get_youtube_queue_status, get_youtube_source_videos,
    get_youtube_sources, get_youtube_videos, import_youtube_cookie_file, retry_douyin_video,
    retry_youtube_video_checked, search_youtube, update_douyin_source, update_douyin_source_enabled,
    update_youtube_source_checked, update_youtube_source_enabled_checked, update_ytdlp, youtube_status,
};
// CONFIG导入已移除 - 现在使用动态配置

#[derive(Embed)]
#[folder = "../../web/build"]
struct Asset;

/// 测试数据库连接是否有效
async fn test_db_connection(db: &DatabaseConnection) -> bool {
    match db
        .execute(Statement::from_string(DatabaseBackend::Sqlite, "SELECT 1"))
        .await
    {
        Ok(_) => {
            debug!("数据库连接测试成功");

            // 进一步检查关键表是否存在
            let table_check_sql = "SELECT name FROM sqlite_master WHERE type='table' AND name IN ('collection','favorite','submission','watch_later','video_source','video','page')";
            match db
                .query_all(Statement::from_string(DatabaseBackend::Sqlite, table_check_sql))
                .await
            {
                Ok(tables) => {
                    debug!("数据库中发现 {} 个关键表", tables.len());
                    if tables.len() < 7 {
                        warn!("数据库连接有效但缺少关键表，发现表数量: {}/7", tables.len());
                        false
                    } else {
                        true
                    }
                }
                Err(e) => {
                    warn!("检查数据库表失败: {}", e);
                    false
                }
            }
        }
        Err(e) => {
            warn!("数据库连接测试失败: {}", e);
            false
        }
    }
}

pub async fn http_server(_database_connection: Arc<DatabaseConnection>) -> Result<()> {
    // 使用主数据库连接
    let optimized_connection = {
        debug!("使用主数据库连接");

        // 验证主数据库连接
        if test_db_connection(&_database_connection).await {
            debug!("主数据库连接验证成功");
        } else {
            warn!("主数据库连接验证失败，HTTP服务器可能无法正常工作");
        }

        _database_connection
    };
    let app = Router::new()
        .route("/api/video-sources", get(get_video_sources))
        .route("/api/video-sources/live", get(stream_video_sources))
        .route("/api/video-sources", post(add_video_source))
        .route("/api/video-sources/bangumi/list", get(get_bangumi_sources_for_merge))
        .route(
            "/api/video-sources/{source_type}/{id}/enabled",
            put(update_video_source_enabled),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/scan-deleted",
            put(update_video_source_scan_deleted),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/scan-deleted-once",
            put(update_video_source_scan_deleted_once),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/download-options",
            put(update_video_source_download_options),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/retry-charge-videos",
            post(retry_charge_videos_for_source),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/reset-path",
            post(reset_video_source_path),
        )
        .route("/api/video-sources/{source_type}/{id}", delete(delete_video_source))
        .route(
            "/api/video-sources/submission/{id}/selected-videos",
            put(update_submission_selected_videos),
        )
        .route(
            "/api/video-sources/{source_type}/{id}/keyword-filters",
            put(update_video_source_keyword_filters).get(get_video_source_keyword_filters),
        )
        .route("/api/validate-regex", post(validate_regex_pattern))
        .route("/api/ai-rename/clear-cache", post(clear_ai_rename_cache))
        .route("/api/ai-rename/clear-cache/{source_type}/{id}", post(clear_ai_rename_cache_for_source))
        .route("/api/{source_type}/{id}/ai-rename-history", post(ai_rename_history))
        .route("/api/videos", get(get_videos))
        .route("/api/videos/live", get(stream_videos))
        .route("/api/videos/{id}", get(get_video))
        .route("/api/videos/{id}", delete(delete_video))
        .route("/api/videos/{id}/refresh-danmaku", post(refresh_video_danmaku))
        .route("/api/videos/{id}/reset", post(reset_video))
        .route("/api/videos/{id}/update-status", post(update_video_status))
        .route("/api/pages/{id}/refresh-danmaku", post(refresh_page_danmaku))
        .route("/api/videos/reset-all", post(reset_all_videos))
        .route("/api/videos/reset-specific-tasks", post(reset_specific_tasks))
        .route("/api/dashboard", get(get_dashboard_data))
        .route("/api/queue/live", get(stream_queue_status))
        .route("/api/reload-config", post(reload_config))
        .route("/api/config", get(get_config))
        .route("/api/config", put(update_config))
        .route("/api/config/name-preview", post(preview_filename_templates))
        // 新的配置管理API路由
        .route("/api/config/item/{key}", get(get_config_item))
        .route(
            "/api/config/item/{key}",
            put(
                |Path(key): Path<String>,
                 Extension(db): Extension<Arc<DatabaseConnection>>,
                 axum::Json(request): axum::Json<UpdateConfigItemRequest>| async move {
                    update_config_item_internal(db, key, request).await.map(ApiResponse::ok)
                },
            ),
        )
        .route(
            "/api/config/batch",
            post(
                |Extension(db): Extension<Arc<DatabaseConnection>>,
                 axum::Json(request): axum::Json<BatchUpdateConfigRequest>| async move {
                    batch_update_config_internal(db, request).await.map(ApiResponse::ok)
                },
            ),
        )
        .route(
            "/api/config/reload",
            post(|Extension(db): Extension<Arc<DatabaseConnection>>| async move {
                reload_config_new_internal(db).await.map(ApiResponse::ok)
            }),
        )
        .route("/api/config/history", get(get_config_history))
        .route("/api/config/migration/status", get(get_config_migration_status))
        .route("/api/config/migrate", post(migrate_config_schema))
        .route("/api/config/validate", post(validate_config))
        .route("/api/config/hot-reload/status", get(get_hot_reload_status))
        // 清理下载暂存残留（当前暂存目录 + 历史暂存目录）
        .route("/api/config/cleanup-staging", post(cleanup_staging_residue))
        // 初始设置API路由
        .route("/api/setup/check", get(check_initial_setup))
        .route("/api/setup/auth-token", post(setup_auth_token))
        .route("/api/credential", put(update_credential))
        .route("/api/credential/test-refresh", post(test_credential_refresh))
        // 扫码登录API路由
        .route("/api/auth/qr/generate", post(generate_qr_code))
        .route("/api/auth/qr/poll", get(poll_qr_status))
        .route("/api/auth/current-user", get(get_current_user))
        .route("/api/auth/clear-credential", post(clear_credential))
        // YouTube 登录状态导入与来源适配（yt-dlp 只解析来源/直链，媒体走项目统一下载器）
        .route("/api/youtube/status", get(youtube_status))
        .route("/api/youtube/ytdlp/update", post(update_ytdlp))
        .route(
            "/api/youtube/cookies",
            post(import_youtube_cookie_file).delete(clear_youtube_credentials),
        )
        .route("/api/youtube/session-check", post(check_youtube_session))
        .route("/api/youtube/search", get(search_youtube))
        .route("/api/youtube/channel-playlists", get(get_youtube_channel_playlists))
        .route("/api/youtube/my-playlists", get(get_youtube_my_playlists))
        .route("/api/youtube/source-videos", get(get_youtube_source_videos))
        .route("/api/youtube/sources", get(get_youtube_sources).post(create_youtube_source_checked))
        .route(
            "/api/youtube/sources/{id}",
            put(update_youtube_source_checked).delete(delete_youtube_source_checked),
        )
        .route(
            "/api/youtube/sources/{id}/enabled",
            put(update_youtube_source_enabled_checked),
        )
        .route("/api/youtube/videos", get(get_youtube_videos))
        .route("/api/youtube/videos/{id}/retry", post(retry_youtube_video_checked))
        .route("/api/youtube/queue-status", get(get_youtube_queue_status))
        // 抖音作者发现/登录；来源 CRUD、下载和视频状态复用上面的外部媒体链路。
        .route("/api/douyin/status", get(douyin_status))
        .route(
            "/api/douyin/cookies",
            post(import_douyin_cookie_file).delete(clear_douyin_credentials),
        )
        .route("/api/douyin/search", get(search_douyin))
        .route("/api/douyin/followings", get(get_douyin_followings))
        .route("/api/douyin/catalog", get(get_douyin_catalog))
        .route("/api/douyin/source-videos", get(get_douyin_source_videos))
        .route("/api/douyin/sources", get(get_douyin_sources).post(create_douyin_source))
        .route(
            "/api/douyin/sources/{id}",
            put(update_douyin_source).delete(delete_douyin_source),
        )
        .route("/api/douyin/sources/{id}/enabled", put(update_douyin_source_enabled))
        .route("/api/tiktok/status", get(tiktok_status))
        .route("/api/tiktok/source-videos", get(get_tiktok_source_videos))
        .route("/api/tiktok/playlists", get(get_tiktok_playlists))
        .route("/api/tiktok/followings", get(get_tiktok_followings))
        .route(
            "/api/tiktok/cookies",
            post(import_tiktok_cookie_file).delete(clear_tiktok_credentials),
        )
        .route("/api/tiktok/secuid", get(tiktok_secuid_status).put(update_tiktok_secuid))
        .route("/api/tiktok/search", get(search_tiktok))
        .route("/api/tiktok/sources", get(get_tiktok_sources).post(create_tiktok_source))
        .route(
            "/api/tiktok/sources/{id}",
            put(update_tiktok_source).delete(delete_tiktok_source),
        )
        .route("/api/tiktok/sources/{id}/enabled", put(update_tiktok_source_enabled))
        .route("/api/douyin/videos", get(get_douyin_videos))
        .route("/api/douyin/videos/{id}/retry", post(retry_douyin_video))
        .route("/api/douyin/queue-status", get(get_douyin_queue_status))
        .route("/api/bangumi/seasons/{season_id}", get(get_bangumi_seasons))
        .route("/api/pugv/up-courses", get(get_pugv_up_courses))
        .route("/api/manga/comic", get(get_manga_comic))
        .route("/api/manga/search", get(get_manga_search))
        .route("/api/manga/chapter/{video_id}", get(get_manga_chapter))
        .route("/api/manga/page/{video_id}/{index}", get(get_manga_page))
        .route("/api/search", get(search_bilibili))
        .route("/api/user/favorites", get(get_user_favorites))
        .route("/api/user/{uid}/favorites", get(get_user_favorites_by_uid))
        .route("/api/favorite/{fid}/validate", get(validate_favorite))
        .route("/api/user/collections/{mid}", get(get_user_collections))
        .route("/api/user/followings", get(get_user_followings))
        .route("/api/user/subscribed-collections", get(get_subscribed_collections))
        .route("/api/submission/{up_id}/videos", get(get_submission_videos))
        .route("/api/logs", get(get_logs))
        .route("/api/logs/stream", get(stream_logs))
        .route("/api/logs/files", get(get_log_files))
        .route("/api/logs/download", get(download_log_file))
        .route("/api/queue-status", get(get_queue_status))
        .route("/api/downloads/progress", get(get_downloads_progress))
        .route("/api/queue/tasks/{task_id}", delete(cancel_queue_task))
        .route("/api/proxy/image", get(proxy_image))
        .route("/api/task-control/status", get(get_task_control_status))
        .route("/api/task-control/pause", post(pause_scanning_endpoint))
        .route("/api/task-control/resume", post(resume_scanning_endpoint))
        .route("/api/task-control/refresh", post(refresh_scanning_endpoint))
        .route("/api/ingest/latest", get(get_latest_ingests))
        .route("/api/ingest/recent", get(get_recent_ingests))
        // 推送通知API
        .route("/api/notification/test", post(test_notification_handler))
        .route("/api/proxy/test", post(test_proxy_handler))
        .route("/api/config/notification", get(get_notification_config))
        .route("/api/config/notification", post(update_notification_config))
        .route("/api/notification/status", get(get_notification_status))
        // 测试API
        .route("/api/test/risk-control", post(test_risk_control_handler))
        // 数据库管理
        .route("/api/database/status", get(get_database_status))
        .route("/api/database/maintenance", post(run_database_maintenance))
        .route("/api/database/backups", get(get_database_backups))
        .route("/api/database/restore", post(restore_database))
        // 外部备份包上传可达数百 MB，单路由放宽 body 上限
        .route(
            "/api/database/restore-upload",
            post(restore_database_upload).layer(axum::extract::DefaultBodyLimit::max(1024 * 1024 * 1024)),
        )
        // 视频流API
        .route("/api/videos/stream/{video_id}", get(stream_video))
        // 新增在线播放API
        .route("/api/videos/{video_id}/cover", get(get_video_local_cover))
        .route("/api/videos/{video_id}/images/{image_index}", get(get_video_local_image))
        .route("/api/videos/{video_id}/play-info", get(get_video_play_info))
        .route("/api/videos/{video_id}/bvid", get(get_video_bvid))
        .route("/api/videos/proxy-stream", get(proxy_video_stream))
        // beta 镜像更新检查（前端角标提示）
        .route("/api/updates/beta", get(get_beta_image_update_status))
        // 验证码相关API
        .route("/captcha", get(serve_captcha_page))
        .route("/api/captcha/info", get(get_captcha_info))
        .route("/api/captcha/submit", post(submit_captcha_result))
        // 先应用认证中间件；CORS 在认证外层，保证扩展的 OPTIONS 预检可直达
        .layer(Extension(optimized_connection.clone()))
        .layer(middleware::from_fn(auth::auth))
        // 扩展同步 TikTok localStorage（webmssdk 数据可达数 MB），放宽 body 上限
        .layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024))
        // 浏览器扩展跨域调用所需的 CORS 头
        .layer(middleware::from_fn(cors_middleware))
        // WebSocket API需要在认证中间件之后
        .merge(ws::router())
        .merge(
            SwaggerUi::new("/swagger-ui/")
                .url("/api-docs/openapi.json", ApiDoc::openapi())
                .config(
                    Config::default()
                        .try_it_out_enabled(true)
                        .persist_authorization(true)
                        .validator_url("none"),
                ),
        )
        .fallback_service(get(frontend_files));
    // 使用动态配置而非静态CONFIG
    // 启动周期性数据库连接健康检查
    let health_check_connection = optimized_connection.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(120)); // 每2分钟检查一次，更快发现问题
        loop {
            interval.tick().await;

            if !test_db_connection(&health_check_connection).await {
                error!("数据库连接健康检查失败！HTTP API可能无法正常工作");

                // mmap模式下不会有表丢失问题，直接报告错误
                error!("数据库连接问题，建议检查数据库状态或重启服务");
            } else {
                debug!("数据库连接健康检查通过");
            }
        }
    });

    let file_size_backfill_connection = optimized_connection.clone();
    tokio::spawn(async move {
        match queue_missing_video_file_size_backfill(file_size_backfill_connection).await {
            Ok(queued) if queued > 0 => info!("已启动后台文件大小统计，待处理视频 {} 条", queued),
            Ok(_) => debug!("没有需要后台统计文件大小的视频"),
            Err(error) => warn!("启动后台文件大小统计失败: {error:#}"),
        }
    });

    let config = crate::config::reload_config();
    let listener = tokio::net::TcpListener::bind(&config.bind_address)
        .await
        .context("bind address failed")?;
    info!("开始运行管理页: http://{}", config.bind_address);
    Ok(axum::serve(listener, ServiceExt::<Request>::into_make_service(app)).await?)
}

async fn frontend_files(uri: Uri) -> impl IntoResponse {
    let mut path = uri.path().trim_start_matches('/');
    if path.is_empty() {
        path = "index.html";
    }

    match Asset::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref())], content.data).into_response()
        }
        None => {
            // 对于SPA路由，如果请求的路径不是文件（没有扩展名），则返回index.html
            if !path.contains('.') {
                match Asset::get("index.html") {
                    Some(content) => {
                        let mime = mime_guess::from_path("index.html").first_or_octet_stream();
                        ([(header::CONTENT_TYPE, mime.as_ref())], content.data).into_response()
                    }
                    None => (StatusCode::NOT_FOUND, "404 Not Found").into_response(),
                }
            } else {
                (StatusCode::NOT_FOUND, "404 Not Found").into_response()
            }
        }
    }
}
