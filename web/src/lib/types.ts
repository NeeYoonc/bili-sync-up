// API 响应包装器

export interface ApiResponse<T> {
	status_code: number;
	data: T;
}

export type YouTubeSourceType =
	| 'subscriptions'
	| 'channel'
	| 'tiktok'
	| 'tiktok_favorite'
	| 'tiktok_collection'
	| 'playlist'
	| 'liked'
	| 'watch_later'
	| 'douyin'
	| 'douyin_liked'
	| 'douyin_collection'
	| 'douyin_watch_later'
	| 'douyin_theater'
	| 'douyin_series'
	| 'douyin_mix';

export interface YouTubeSource {
	id: number;
	source_type: YouTubeSourceType;
	name: string;
	url: string;
	path: string;
	enabled: boolean;
	scan_deleted_videos: boolean;
	scan_deleted_videos_once: boolean;
	audio_only: boolean;
	audio_only_m4a_only: boolean;
	flat_folder: boolean;
	generate_image_post_video: boolean; // 图文作品是否额外合成幻灯片 MP4
	download_danmaku: boolean;
	download_subtitle: boolean;
	ai_subtitle_language: string;
	ai_rename: boolean;
	ai_rename_video_prompt: string;
	ai_rename_audio_prompt: string;
	ai_rename_enable_multi_page: boolean;
	ai_rename_enable_collection: boolean;
	ai_rename_enable_bangumi: boolean;
	ai_rename_rename_parent_dir: boolean;
	filter_option?: FilterOption | null;
	blacklist_keywords: string[];
	whitelist_keywords: string[];
	case_sensitive: boolean;
	min_duration_seconds?: number | null;
	max_duration_seconds?: number | null;
	published_after?: string | null;
	published_before?: string | null;
	selected_videos: string[];
	selected_channels: string[];
	last_scan_at?: string | null;
	pending_count: number;
	completed_count: number;
	failed_count: number;
	skipped_count: number;
}

export interface CreateYouTubeSourceRequest {
	source_type: YouTubeSourceType;
	name: string;
	url?: string;
	path: string;
	audio_only: boolean;
	audio_only_m4a_only?: boolean;
	flat_folder?: boolean;
	generate_image_post_video?: boolean;
	download_danmaku?: boolean;
	download_subtitle: boolean;
	ai_subtitle_language?: string;
	ai_rename?: boolean;
	ai_rename_video_prompt?: string;
	ai_rename_audio_prompt?: string;
	ai_rename_enable_multi_page?: boolean;
	ai_rename_enable_collection?: boolean;
	ai_rename_enable_bangumi?: boolean;
	ai_rename_rename_parent_dir?: boolean;
	filter_option?: FilterOption;
	blacklist_keywords?: string[];
	whitelist_keywords?: string[];
	case_sensitive?: boolean;
	min_duration_seconds?: number | null;
	max_duration_seconds?: number | null;
	published_after?: string;
	published_before?: string;
	selected_videos?: string[];
	selected_channels?: string[];
}

export interface YouTubeVideo {
	id: number;
	source_id: number;
	youtube_id: string;
	url: string;
	title: string;
	uploader: string;
	thumbnail?: string | null;
	published_at?: string | null;
	duration_seconds?: number | null;
	download_status: 'pending' | 'downloading' | 'completed' | 'failed' | 'skipped' | 'unavailable';
	retry_count: number;
	output_path?: string | null;
	error_message?: string | null;
}

export interface YouTubeStatusResponse {
	ytdlp_available: boolean;
	ytdlp_version?: string | null;
	/** 是否导入过凭证（只读本地，不做联网探测） */
	logged_in: boolean;
	/** 最近一次联网登录探测的结论，由后台守护任务刷新；从未检查过时为 null */
	session_check?: YouTubeSessionCheck | null;
	default_output_path: string;
	container_runtime: boolean;
	cookie_path: string;
}

export interface YtDlpUpdateResponse {
	/** 本次是否真的下载并替换了 yt-dlp */
	updated: boolean;
	previous_version?: string | null;
	current_version?: string | null;
	latest_version: string;
	message: string;
}

export interface YouTubeSessionCheck {
	/** valid：探测确实登录成功；expired：确实返回未登录；unclear：代理/风控/超时等无法判断 */
	state: 'valid' | 'expired' | 'unclear';
	message: string;
	checked_at: string;
}

export interface DouyinStatusResponse {
	logged_in: boolean;
	cookie_path: string;
}

export interface TikTokStatusResponse {
	logged_in: boolean;
	cookie_path: string;
}

export interface TikTokSecUidStatusResponse {
	/** 手动设置并保存的账号 secUid；未设置时为 null */
	manual_sec_uid: string | null;
}

export interface YouTubeSearchRequest {
	keyword: string;
	source_type: 'channel' | 'playlist';
}

export interface YouTubeSearchResponse {
	success: boolean;
	results: SearchResultItem[];
	total: number;
}

export interface YouTubeSourceVideosRequest {
	url?: string;
	source_type: 'subscriptions' | 'channel' | 'playlist' | 'liked' | 'watch_later';
	page?: number;
	page_size?: number;
	keyword?: string;
}

export interface YouTubeLoginResponse {
	logged_in: boolean;
	message: string;
}

/** 删除外源平台（YouTube/抖音/TikTok）本地凭证的返回；幂等，本来没凭证也返回成功 */
export interface CredentialClearResponse {
	platform: string;
	logged_in: boolean;
	message: string;
}

export interface UpdateYouTubeSourceRequest {
	name?: string;
	path?: string;
	audio_only?: boolean;
	audio_only_m4a_only?: boolean;
	flat_folder?: boolean;
	generate_image_post_video?: boolean;
	download_danmaku?: boolean;
	download_subtitle?: boolean;
	ai_subtitle_language?: string;
	ai_rename?: boolean;
	ai_rename_video_prompt?: string;
	ai_rename_audio_prompt?: string;
	ai_rename_enable_multi_page?: boolean;
	ai_rename_enable_collection?: boolean;
	ai_rename_enable_bangumi?: boolean;
	ai_rename_rename_parent_dir?: boolean;
	filter_option?: FilterOption | null;
	inherit_filter_option?: boolean;
	blacklist_keywords?: string[];
	whitelist_keywords?: string[];
	case_sensitive?: boolean;
	min_duration_seconds?: number | null;
	max_duration_seconds?: number | null;
	published_after?: string | null;
	published_before?: string | null;
}

export interface YouTubeQueueStatusResponse {
	pending: number;
	downloading: number;
	completed: number;
	failed: number;
	skipped: number;
	tasks: YouTubeVideo[];
}

// 排序字段枚举
export type SortBy =
	| 'id'
	| 'name'
	| 'upper_name'
	| 'created_at'
	| 'pubtime'
	| 'is_charge_video'
	| 'file_size';

// 排序顺序枚举
export type SortOrder = 'asc' | 'desc';

// 请求参数类型
export interface VideosRequest {
	platform?: 'bilibili' | 'youtube' | 'douyin' | 'tiktok';
	youtube?: number;
	collection?: number;
	favorite?: number;
	submission?: number;
	watch_later?: number;
	bangumi?: number;
	pugv?: number;
	manga?: number;
	query?: string;
	page?: number;
	page_size?: number;
	show_failed_only?: boolean;
	min_height?: number;
	max_height?: number;
	sort_by?: SortBy;
	sort_order?: SortOrder;
}

// 关键词过滤模式类型
export type KeywordFilterMode = 'blacklist' | 'whitelist';

// 视频/音频流过滤配置
export type VideoQuality =
	| 'Quality360p'
	| 'Quality480p'
	| 'Quality720p'
	| 'Quality1080p'
	| 'Quality1080pPLUS'
	| 'QualityAiRepair'
	| 'Quality1080p60'
	| 'Quality4k'
	| 'QualityHdr'
	| 'QualityDolby'
	| 'Quality8k';

export type AudioQuality =
	| 'Quality64k'
	| 'Quality132k'
	| 'QualityDolby'
	| 'QualityHiRES'
	| 'QualityDolbyBangumi'
	| 'Quality192k';

export type VideoCodec = 'AVC' | 'HEV' | 'AV1';

export interface FilterOption {
	video_max_quality: VideoQuality;
	video_min_quality: VideoQuality;
	audio_max_quality: AudioQuality;
	audio_min_quality: AudioQuality;
	codecs: VideoCodec[];
	no_dolby_video: boolean;
	no_dolby_audio: boolean;
	no_hdr: boolean;
	no_hires: boolean;
	prefer_douyin_original: boolean;
}

// 视频来源类型
export interface VideoSource {
	id: number;
	name: string;
	enabled: boolean;
	path: string;
	url?: string;
	source_type?: YouTubeSourceType;
	last_scan_at?: string | null;
	pending_count?: number;
	completed_count?: number;
	failed_count?: number;
	latest_row_at?: string | null; // 最近一条视频的发布时间（北京时间）
	scan_deleted_videos: boolean;
	scan_deleted_videos_once: boolean;
	// 类型特有的ID字段
	f_id?: number; // 收藏夹ID
	s_id?: number; // 合集ID
	m_id?: number; // UP主ID (用于合集)
	collection_type?: string; // 合集类型: season/series
	collection_aggregate_enabled: boolean; // 合集源：是否启用合集聚合
	collection_aggregate_season_number?: number; // 合集源：缓存的绝对季度编号
	upper_id?: number; // UP主ID (用于投稿)
	season_id?: string; // 番剧season_id
	media_id?: string; // 番剧media_id
	selected_seasons?: string[];
	selected_videos?: string | null; // 投稿源：选中视频（JSON字符串）
	use_dynamic_api?: boolean; // 投稿源：是否使用动态API
	filter_option?: FilterOption | null; // 视频源级流过滤配置，空表示继承全局
	// 新的双列表模式关键词过滤
	blacklist_keywords?: string[]; // 黑名单关键词列表（匹配的视频将被排除）
	whitelist_keywords?: string[]; // 白名单关键词列表（只下载匹配的视频）
	case_sensitive: boolean; // 是否区分大小写
	min_duration_seconds?: number; // 最短时长（秒）
	max_duration_seconds?: number; // 最长时长（秒）
	published_after?: string; // 投稿起始日期（YYYY-MM-DD，含当天）
	published_before?: string; // 投稿截止日期（YYYY-MM-DD，含当天）
	// 向后兼容的旧字段
	keyword_filters?: string[]; // 【已废弃】关键词过滤器列表（支持正则表达式）
	keyword_filter_mode?: KeywordFilterMode; // 【已废弃】关键词过滤模式
	// 下载选项
	audio_only: boolean; // 仅下载音频（输出m4a格式）
	audio_only_m4a_only: boolean; // 仅音频时只保留m4a（不下载封面/nfo/弹幕/字幕）
	flat_folder: boolean; // 平铺目录模式（不为每个视频创建子文件夹）
	generate_image_post_video?: boolean; // 图文作品是否额外合成幻灯片 MP4
	split_chapters_after_download: boolean; // 下载后按播放器章节切分为独立视频
	download_charge_videos: boolean; // 是否下载充电视频
	download_danmaku: boolean; // 是否下载弹幕
	download_subtitle: boolean; // 是否下载字幕
	download_ai_subtitle: boolean; // 是否下载 B 站 AI 字幕；外部源无独立开关，回显为字幕开关状态
	ai_subtitle_language: string; // AI 字幕优先语言
	ai_rename: boolean; // 是否启用AI重命名
	ai_rename_video_prompt: string; // AI重命名视频提示词
	ai_rename_audio_prompt: string; // AI重命名音频提示词
	ai_rename_enable_multi_page: boolean; // 对多P视频启用AI重命名
	ai_rename_enable_collection: boolean; // 对合集视频启用AI重命名
	ai_rename_enable_bangumi: boolean; // 对番剧启用AI重命名
	ai_rename_rename_parent_dir: boolean; // AI重命名时重命名上级目录
}

// 视频来源响应类型
export interface VideoSourcesResponse {
	collection: VideoSource[];
	favorite: VideoSource[];
	submission: VideoSource[];
	watch_later: VideoSource[];
	bangumi: VideoSource[];
	pugv: VideoSource[];
	manga: VideoSource[];
	youtube: VideoSource[];
	douyin: VideoSource[];
	tiktok: VideoSource[];
}

// 视频信息类型
export interface VideoInfo {
	id: number;
	bvid: string;
	name: string;
	upper_name: string;
	path: string;
	category: number;
	download_status: [number, number, number, number, number];
	cover: string;
	valid: boolean;
	is_charge_video: boolean;
	is_image_post?: boolean;
	// 图集作品是否只由视频段组成（多段视频/动态，没有可查看的原图）
	image_post_video_only?: boolean;
	is_story?: boolean; // 抖音日常 story 作品
	image_urls?: string[];
	bangumi_title?: string; // 番剧真实标题，用于番剧类型视频的显示
	url?: string; // 平台原始视频地址（外部平台使用）
	skip_reason?: string; // 主动跳过下载的原因（如未达到最低分辨率）；无此字段表示正常
}

// 视频列表响应类型
export interface VideosResponse {
	videos: VideoInfo[];
	total_count: number;
	file_size_stats_pending: boolean;
}

// 分页信息类型
export interface PageInfo {
	id: number;
	pid: number;
	name: string;
	download_status: [number, number, number, number, number];
	path?: string;
	danmaku_last_synced_at?: string;
	danmaku_sync_generation: number;
	danmaku_cid_snapshot?: number;
	danmaku_last_write_count: number;
}

// 视频所属来源标签
export interface VideoSourceTag {
	source_id: number;
	source_type: string;
	source_type_label: string;
	source_name: string;
	split_chapters_after_download: boolean;
	audio_only: boolean;
	audio_only_m4a_only: boolean;
	flat_folder: boolean;
	generate_image_post_video: boolean;
}

// 漫画一话（一个 CBZ 压缩包）里的单页
export interface MangaChapterPage {
	index: number;
	name: string;
	size: number;
}

// 漫画一话的阅读清单（对应本地 CBZ 压缩包）
export interface MangaChapterResponse {
	success: boolean;
	video_id: number;
	title: string;
	path: string;
	size_bytes: number;
	page_count: number;
	pages: MangaChapterPage[];
}

// 单个视频响应类型
export interface VideoResponse {
	video: VideoInfo;
	pages: PageInfo[];
	source?: VideoSourceTag | null;
}

// 重置视频响应类型
export interface ResetVideoResponse {
	resetted: boolean;
	video: number;
	pages: number[];
}

// 批量重置所有视频响应类型
export interface ResetAllVideosResponse {
	resetted: boolean;
	resetted_videos_count: number;
	resetted_pages_count: number;
}

export interface RetryChargeVideosResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	resetted: boolean;
	resetted_videos_count: number;
	resetted_pages_count: number;
	message: string;
}

// 错误类型枚举
export enum ErrorType {
	Network = 'Network',
	Permission = 'Permission',
	Authentication = 'Authentication',
	Authorization = 'Authorization',
	NotFound = 'NotFound',
	RateLimit = 'RateLimit',
	ServerError = 'ServerError',
	ClientError = 'ClientError',
	Parse = 'Parse',
	Timeout = 'Timeout',
	FileSystem = 'FileSystem',
	Configuration = 'Configuration',
	RiskControl = 'RiskControl',
	Unknown = 'Unknown'
}

// 错误类型的中文描述
export const ErrorTypeMessages: Record<ErrorType, string> = {
	[ErrorType.Network]: '网络连接错误',
	[ErrorType.Permission]: '权限不足',
	[ErrorType.Authentication]: '认证失败',
	[ErrorType.Authorization]: '授权失败',
	[ErrorType.NotFound]: '资源未找到',
	[ErrorType.RateLimit]: '请求过于频繁',
	[ErrorType.ServerError]: '服务器内部错误',
	[ErrorType.ClientError]: '客户端错误',
	[ErrorType.Parse]: '解析错误',
	[ErrorType.Timeout]: '超时错误',
	[ErrorType.FileSystem]: '文件系统错误',
	[ErrorType.Configuration]: '配置错误',
	[ErrorType.RiskControl]: '风控触发',
	[ErrorType.Unknown]: '未知错误'
};

// 分类后的错误信息
export interface ClassifiedError {
	error_type: ErrorType;
	message: string;
	status_code?: number;
	should_retry: boolean;
	should_ignore: boolean;
	user_friendly_message?: string;
}

// API 错误类型
export interface ApiError extends ClassifiedError {
	status?: number;
	timestamp?: string;
	request_id?: string;
}

// 添加视频源请求类型
export interface AddVideoSourceRequest {
	source_type: string;
	source_id: string;
	up_id?: string;
	name: string;
	path: string;
	cover?: string;
	collection_type?: string;
	collection_aggregate_enabled?: boolean;
	media_id?: string;
	ep_id?: string;
	download_all_seasons?: boolean;
	selected_seasons?: string[];
	selected_videos?: string[];
	merge_to_source_id?: number;
	keyword_filters?: string[]; // 关键词过滤器列表（支持正则表达式）
	keyword_filter_mode?: KeywordFilterMode; // 关键词过滤模式: "blacklist"（排除匹配）或 "whitelist"（只下载匹配）
	filter_option?: FilterOption | null; // 视频源级流过滤配置，空表示继承全局
	// 下载选项
	audio_only?: boolean; // 仅下载音频（输出m4a格式）
	audio_only_m4a_only?: boolean; // 仅音频时只保留m4a（不下载封面/nfo/弹幕/字幕）
	flat_folder?: boolean; // 平铺目录模式（不为每个视频创建子文件夹）
	split_chapters_after_download?: boolean; // 下载后按播放器章节切分为独立视频
	download_charge_videos?: boolean; // 是否下载充电视频（默认true）
	download_danmaku?: boolean; // 是否下载弹幕（默认true）
	download_subtitle?: boolean; // 是否下载字幕（默认true）
	download_ai_subtitle?: boolean; // 是否下载 B 站 AI 字幕（默认 true）；外部源忽略该字段
	ai_subtitle_language?: string; // AI 字幕优先语言（默认 zh-CN）
	use_dynamic_api?: boolean; // 投稿源：是否使用动态API
	ai_rename?: boolean; // 是否启用AI重命名（默认false）
	ai_rename_video_prompt?: string; // AI重命名视频提示词
	ai_rename_audio_prompt?: string; // AI重命名音频提示词
	// AI重命名高级选项
	ai_rename_enable_multi_page?: boolean; // 对多P视频启用AI重命名
	ai_rename_enable_collection?: boolean; // 对合集视频启用AI重命名
	ai_rename_enable_bangumi?: boolean; // 对番剧启用AI重命名
	ai_rename_rename_parent_dir?: boolean; // AI重命名时重命名上级目录
}

// 添加视频源响应类型
export interface AddVideoSourceResponse {
	success: boolean;
	message: string;
	source_id?: number;
}

// 删除视频源响应类型
export interface DeleteVideoSourceResponse {
	success: boolean;
	message: string;
}

// 删除视频响应类型
export interface DeleteVideoResponse {
	success: boolean;
	video_id: number;
	message: string;
}

// 配置响应类型
export interface ConfigResponse {
	video_name: string;
	page_name: string;
	multi_page_name?: string;
	bangumi_name?: string;
	folder_structure: string;
	bangumi_folder_name?: string;
	collection_folder_mode?: string;
	collection_unified_name?: string;
	time_format: string;
	interval: number;
	// 暂停自动扫描的平台（bilibili/youtube/douyin/tiktok），空数组 = 全部监控中
	paused_scan_platforms: string[];
	nfo_time_type: string;
	nfo_include_genre: boolean;
	parallel_download_enabled: boolean;
	parallel_download_threads: number;
	parallel_download_use_aria2: boolean;
	parallel_download_googlevideo_max_connections?: number;
	split_chapters_after_download?: boolean;
	proxy?: string;
	youtube_proxy?: string;
	// 新增视频质量设置
	video_max_quality?: string;
	video_min_quality?: string;
	audio_max_quality?: string;
	audio_min_quality?: string;
	codecs?: string[];
	no_dolby_video?: boolean;
	no_dolby_audio?: boolean;
	no_hdr?: boolean;
	no_hires?: boolean;
	prefer_douyin_original?: boolean;
	// 新增弹幕设置
	danmaku_duration?: number;
	danmaku_font?: string;
	danmaku_font_size?: number;
	danmaku_width_ratio?: number;
	danmaku_horizontal_gap?: number;
	danmaku_lane_size?: number;
	danmaku_float_percentage?: number;
	danmaku_bottom_percentage?: number;
	danmaku_opacity?: number;
	danmaku_bold?: boolean;
	danmaku_outline?: number;
	danmaku_time_offset?: number;
	danmaku_update_enabled?: boolean;
	danmaku_update_fresh_days?: number;
	danmaku_update_fresh_interval_hours?: number;
	danmaku_update_mature_days?: number;
	danmaku_update_mature_interval_days?: number;
	danmaku_update_cold_days?: number;
	danmaku_update_cold_interval_days?: number;
	// 新增并发控制设置
	concurrent_video?: number;
	concurrent_page?: number;
	rate_limit?: number;
	rate_duration?: number;
	// 新增其他设置
	cdn_sorting?: boolean;
	// UP主投稿风控配置
	large_submission_threshold?: number;
	base_request_delay?: number;
	large_submission_delay_multiplier?: number;
	enable_progressive_delay?: boolean;
	max_delay_multiplier?: number;
	enable_incremental_fetch?: boolean;
	incremental_fallback_to_full?: boolean;
	enable_batch_processing?: boolean;
	batch_size?: number;
	batch_delay_seconds?: number;
	enable_auto_backoff?: boolean;
	auto_backoff_base_seconds?: number;
	auto_backoff_max_multiplier?: number;
	source_delay_seconds?: number;
	submission_source_delay_seconds?: number;
	enable_dynamic_api_delay?: boolean;
	dynamic_api_delay_multiplier?: number;
	enable_large_source_download_limit?: boolean;
	large_source_download_threshold?: number;
	large_source_download_page_threshold?: number;
	large_source_max_videos_per_round?: number;
	large_source_max_pages_per_round?: number;
	large_source_concurrent_video?: number;
	large_source_concurrent_page?: number;
	large_source_playurl_limit?: number;
	large_source_playurl_duration_ms?: number;
	audio_only_use_low_qn_for_playurl?: boolean;
	// UP主投稿源扫描策略
	submission_scan_batch_size?: number;
	submission_adaptive_scan?: boolean;
	submission_adaptive_max_hours?: number;
	// 扫描已删除视频设置
	scan_deleted_videos?: boolean;
	// aria2监控配置
	enable_aria2_health_check?: boolean;
	enable_aria2_auto_restart?: boolean;
	aria2_health_check_interval?: number;
	// 多P视频目录结构配置
	multi_page_use_season_structure?: boolean;
	// 结构变化时自动整理已下载分页
	auto_reorganize_pages?: boolean;
	// 文件名严格清洗：去掉标题里的 emoji、颜文字等特殊字符
	filename_strict_cleaning?: boolean;
	download_staging_dir?: string;
	// 历史下载暂存目录（切换暂存目录后遗留的旧目录）
	download_staging_previous_dirs?: string[];
	download_staging_auto_dirs?: string[];
	// 合集目录结构配置
	collection_use_season_structure?: boolean;
	// 番剧目录结构配置
	bangumi_use_season_structure?: boolean;
	// B站凭证信息
	credential?: {
		sessdata: string;
		bili_jct: string;
		buvid3?: string;
		buvid4?: string;
		dedeuserid: string;
		dedeuserid_ckmd5?: string;
		ac_time_value: string;
	};
	// UP主头像保存路径
	upper_path?: string;
	// 添加源页快捷订阅路径模板
	favorite_quick_subscribe_path?: string;
	collection_quick_subscribe_path?: string;
	submission_quick_subscribe_path?: string;
	bangumi_quick_subscribe_path?: string;
	pugv_quick_subscribe_path?: string;
	manga_quick_subscribe_path?: string;
	// 平台 × 订阅类型路径模板（key 形如 `youtube:channel`；缺失时 B 站回退上面 6 个旧字段）
	quick_subscribe_paths?: Record<string, string>;
	// ffmpeg 路径（可填 ffmpeg.exe 文件路径或其所在目录）
	ffmpeg_path?: string;
	// 风控验证配置
	risk_control?: {
		enabled: boolean;
		mode: string;
		timeout: number;
		auto_solve?: {
			service?: string;
			api_key?: string;
			max_retries?: number;
			solve_timeout?: number;
		};
	};
	// AI重命名配置
	ai_rename?: AiRenameConfig;
	// 服务器绑定地址
	bind_address: string;
}

export interface FilenamePreviewRequest {
	video_name?: string;
	page_name?: string;
	multi_page_name?: string;
	bangumi_name?: string;
	folder_structure?: string;
	bangumi_folder_name?: string;
	collection_folder_mode?: string;
	collection_unified_name?: string;
	time_format?: string;
	multi_page_use_season_structure?: boolean;
	collection_use_season_structure?: boolean;
	bangumi_use_season_structure?: boolean;
}

export interface FilenamePreviewFile {
	label: string;
	path: string;
}

export interface FilenamePreviewItem {
	key: string;
	title: string;
	description: string;
	active: boolean;
	files: FilenamePreviewFile[];
}

export interface FilenamePreviewResponse {
	items: FilenamePreviewItem[];
	warnings: string[];
}

// AI重命名配置类型
export interface AiRenameConfig {
	enabled: boolean;
	provider: string;
	base_url: string;
	api_key?: string;
	deepseek_web_token?: string;
	model: string;
	timeout_seconds: number;
	video_prompt_hint: string;
	audio_prompt_hint: string;
	rename_parent_dir: boolean;
}

// 更新配置请求类型
export interface UpdateConfigRequest {
	video_name?: string;
	page_name?: string;
	multi_page_name?: string;
	bangumi_name?: string;
	folder_structure?: string;
	bangumi_folder_name?: string;
	collection_folder_mode?: string;
	collection_unified_name?: string;
	time_format?: string;
	interval?: number;
	paused_scan_platforms?: string[];
	nfo_time_type?: string;
	nfo_include_genre?: boolean;
	parallel_download_enabled?: boolean;
	parallel_download_threads?: number;
	parallel_download_use_aria2?: boolean;
	parallel_download_googlevideo_max_connections?: number;
	split_chapters_after_download?: boolean;
	proxy?: string;
	youtube_proxy?: string;
	// 新增视频质量设置
	video_max_quality?: string;
	video_min_quality?: string;
	audio_max_quality?: string;
	audio_min_quality?: string;
	codecs?: string[];
	no_dolby_video?: boolean;
	no_dolby_audio?: boolean;
	no_hdr?: boolean;
	no_hires?: boolean;
	prefer_douyin_original?: boolean;
	// 新增弹幕设置
	danmaku_duration?: number;
	danmaku_font?: string;
	danmaku_font_size?: number;
	danmaku_width_ratio?: number;
	danmaku_horizontal_gap?: number;
	danmaku_lane_size?: number;
	danmaku_float_percentage?: number;
	danmaku_bottom_percentage?: number;
	danmaku_opacity?: number;
	danmaku_bold?: boolean;
	danmaku_outline?: number;
	danmaku_time_offset?: number;
	danmaku_update_enabled?: boolean;
	danmaku_update_fresh_days?: number;
	danmaku_update_fresh_interval_hours?: number;
	danmaku_update_mature_days?: number;
	danmaku_update_mature_interval_days?: number;
	danmaku_update_cold_days?: number;
	danmaku_update_cold_interval_days?: number;
	// 新增并发控制设置
	concurrent_video?: number;
	concurrent_page?: number;
	rate_limit?: number;
	rate_duration?: number;
	// 新增其他设置
	cdn_sorting?: boolean;
	// UP主投稿风控配置
	large_submission_threshold?: number;
	base_request_delay?: number;
	large_submission_delay_multiplier?: number;
	enable_progressive_delay?: boolean;
	max_delay_multiplier?: number;
	enable_incremental_fetch?: boolean;
	incremental_fallback_to_full?: boolean;
	enable_batch_processing?: boolean;
	batch_size?: number;
	batch_delay_seconds?: number;
	enable_auto_backoff?: boolean;
	auto_backoff_base_seconds?: number;
	auto_backoff_max_multiplier?: number;
	source_delay_seconds?: number;
	submission_source_delay_seconds?: number;
	enable_dynamic_api_delay?: boolean;
	dynamic_api_delay_multiplier?: number;
	enable_large_source_download_limit?: boolean;
	large_source_download_threshold?: number;
	large_source_download_page_threshold?: number;
	large_source_max_videos_per_round?: number;
	large_source_max_pages_per_round?: number;
	large_source_concurrent_video?: number;
	large_source_concurrent_page?: number;
	large_source_playurl_limit?: number;
	large_source_playurl_duration_ms?: number;
	audio_only_use_low_qn_for_playurl?: boolean;
	// UP主投稿源扫描策略
	submission_scan_batch_size?: number;
	submission_adaptive_scan?: boolean;
	submission_adaptive_max_hours?: number;
	// 扫描已删除视频设置
	scan_deleted_videos?: boolean;
	// aria2监控配置
	enable_aria2_health_check?: boolean;
	enable_aria2_auto_restart?: boolean;
	aria2_health_check_interval?: number;
	// 多P视频目录结构配置
	multi_page_use_season_structure?: boolean;
	// 结构变化时自动整理已下载分页
	auto_reorganize_pages?: boolean;
	// 文件名严格清洗：去掉标题里的 emoji、颜文字等特殊字符
	filename_strict_cleaning?: boolean;
	download_staging_dir?: string;
	// 合集目录结构配置
	collection_use_season_structure?: boolean;
	// 番剧目录结构配置
	bangumi_use_season_structure?: boolean;
	// UP主头像保存路径
	upper_path?: string;
	// 添加源页快捷订阅路径模板
	favorite_quick_subscribe_path?: string;
	collection_quick_subscribe_path?: string;
	submission_quick_subscribe_path?: string;
	bangumi_quick_subscribe_path?: string;
	pugv_quick_subscribe_path?: string;
	manga_quick_subscribe_path?: string;
	// 平台 × 订阅类型路径模板（key 形如 `youtube:channel`；缺失时 B 站回退上面 6 个旧字段）
	quick_subscribe_paths?: Record<string, string>;
	// ffmpeg 路径（可填 ffmpeg.exe 文件路径或其所在目录）
	ffmpeg_path?: string;
	// 风控验证配置
	risk_control_enabled?: boolean;
	risk_control_mode?: string;
	risk_control_timeout?: number;
	// 自动验证配置
	risk_control_auto_solve_service?: string;
	risk_control_auto_solve_api_key?: string;
	risk_control_auto_solve_max_retries?: number;
	risk_control_auto_solve_timeout?: number;
	// AI重命名配置
	ai_rename_enabled?: boolean;
	ai_rename_provider?: string;
	ai_rename_base_url?: string;
	ai_rename_api_key?: string;
	ai_rename_deepseek_web_token?: string;
	ai_rename_model?: string;
	ai_rename_timeout_seconds?: number;
	ai_rename_video_prompt_hint?: string;
	ai_rename_audio_prompt_hint?: string;
	ai_rename_rename_parent_dir?: boolean;
	// 服务器绑定地址
	bind_address?: string;
}

// 更新配置响应类型
export interface UpdateConfigResponse {
	success: boolean;
	message: string;
	updated_files?: number;
	resetted_nfo_videos_count?: number;
	resetted_nfo_pages_count?: number;
}

export interface RefreshDanmakuResponse {
	success: boolean;
	refreshed_pages: number;
	message: string;
}

// 搜索请求类型
export interface SearchRequest {
	keyword: string;
	search_type: 'video' | 'bili_user' | 'media_bangumi';
	page?: number;
	page_size?: number;
}

// 搜索结果项类型
export interface SearchResultItem {
	result_type: string;
	title: string;
	author: string;
	bvid?: string;
	aid?: number;
	mid?: number;
	season_id?: string;
	media_id?: string;
	cover: string;
	description: string;
	duration?: string;
	pubdate?: number;
	play?: number;
	danmaku?: number;
	follower?: number; // 粉丝数（UP主搜索结果）
	youtube_url?: string;
	channel_id?: string;
	/** 漫画搜索结果携带的 comic_id（result_type === 'manga'） */
	manga_comic_id?: string;
}

// 搜索响应类型
export interface SearchResponse {
	success: boolean;
	results: SearchResultItem[];
	total: number;
	num_pages: number;
	page: number;
	page_size: number;
}

// 用户信息类型
export interface UserInfo {
	user_id: string | number;
	username: string;
	avatar_url?: string;
}

// 用户收藏夹类型
export interface UserFavoriteFolder {
	id: number | string;
	fid?: number | string;
	name?: string;
	title?: string;
	media_count: number;
	cover?: string;
	created?: number;
}

// 用户合集/系列项类型
export interface UserCollectionItem {
	collection_type: string;
	sid: string;
	name: string;
	cover: string;
	description: string;
	total: number;
	ptime?: number;
	mid: number;
}

// 用户合集响应类型
export interface UserCollectionsResponse {
	success: boolean;
	collections: UserCollectionItem[];
	total: number;
	page: number;
	page_size: number;
}

// 视频分类类型
export type VideoCategory =
	| 'collection'
	| 'favorite'
	| 'submission'
	| 'watch_later'
	| 'bangumi'
	| 'pugv'
	| 'manga';

// 番剧季度信息类型
export interface BangumiSeasonInfo {
	season_id: string;
	season_title: string;
	full_title?: string;
	media_id?: string;
	cover?: string;
	episode_count?: number; // 集数
	description?: string; // 简介
}

// 番剧季度响应类型
export interface BangumiSeasonsResponse {
	success: boolean;
	data: BangumiSeasonInfo[];
}

// 讲师（UP 主）名下的一门课程
export interface PugvCourseItem {
	season_id: string;
	title: string;
	cover?: string | null;
	/** 课时数 */
	episode_count?: number | null;
	/** 课程列表里的进度文案，例如「已更新479课时」 */
	status?: string | null;
	subtitle?: string | null;
}

// 讲师（UP 主）名下全部课程响应类型
export interface PugvUpCoursesResponse {
	success: boolean;
	up_id: string;
	data: PugvCourseItem[];
}

// 哔哩哔哩漫画作品信息（添加漫画源时自动填名）
export interface MangaComicResponse {
	success: boolean;
	comic_id: string;
	title: string;
	author: string;
	cover: string;
	intro: string;
	/** 章节总数 */
	episode_count: number;
	is_finish: boolean;
}

// 哔哩哔哩漫画关键词搜索结果
export interface MangaSearchResult {
	comic_id: string;
	title: string;
	author: string;
	cover: string;
	/** 题材标签 */
	styles: string[];
	is_finish: boolean;
	/** 站点详情页链接 */
	url: string;
}

export interface MangaSearchResponse {
	success: boolean;
	keyword: string;
	page: number;
	/** 本页之后是否还有更多结果 */
	has_more: boolean;
	results: MangaSearchResult[];
}

// 番剧源选项（用于合并选择）
export interface BangumiSourceOption {
	id: number;
	name: string;
	path: string;
	season_id: string | null;
	media_id: string | null;
	download_all_seasons: boolean;
	selected_seasons_count: number;
}

// 番剧源列表响应
export interface BangumiSourceListResponse {
	success: boolean;
	bangumi_sources: BangumiSourceOption[];
	total_count: number;
}

// 关注的UP主信息类型
export interface UserFollowing {
	mid: number;
	name: string;
	face: string;
	sign: string;
	official_verify?: OfficialVerify;
	follower?: number; // 粉丝数
}

// 官方认证信息类型
export interface OfficialVerify {
	type: number;
	desc: string;
}

export interface UserCollectionInfo {
	sid: string;
	name: string;
	cover: string;
	description: string;
	total: number;
	collection_type: string;
	up_name: string;
	up_mid: number;
}

// 队列任务信息类型
export interface QueueTaskInfo {
	task_id: string;
	task_type: string;
	description: string;
	created_at: string;
}

// 队列信息类型
export interface QueueInfo {
	length: number;
	is_processing: boolean;
	tasks: QueueTaskInfo[];
}

// AI 批量重命名响应类型
export interface BatchRenameResponse {
	success: boolean;
	renamed_count: number;
	skipped_count: number;
	failed_count: number;
	message: string;
	// 后端改成任务队列后：true 表示任务只是加入队列，真正的重命名在后台执行
	queued?: boolean;
}

// 配置队列信息类型
export interface ConfigQueueInfo {
	update_length: number;
	reload_length: number;
	is_processing: boolean;
	update_tasks: QueueTaskInfo[];
	reload_tasks: QueueTaskInfo[];
}

// 队列状态响应类型
export interface QueueStatusResponse {
	is_scanning: boolean;
	delete_queue: QueueInfo;
	video_delete_queue: QueueInfo;
	add_queue: QueueInfo;
	danmaku_queue: QueueInfo;
	ai_rename_queue: QueueInfo;
	config_queue: ConfigQueueInfo;
}

export interface CancelQueueTaskResponse {
	success: boolean;
	task_id: string;
	message: string;
}

// 状态更新相关类型
export interface StatusUpdate {
	status_index: number;
	status_value: number;
}

export interface PageStatusUpdate {
	page_id: number;
	updates: StatusUpdate[];
}

export interface UpdateVideoStatusRequest {
	video_updates?: StatusUpdate[];
	page_updates?: PageStatusUpdate[];
}

export interface UpdateVideoStatusResponse {
	success: boolean;
	video: VideoInfo;
	pages: PageInfo[];
}

// 更新视频源启用状态请求类型
export interface UpdateVideoSourceEnabledRequest {
	enabled: boolean;
}

// 更新视频源启用状态响应类型
export interface UpdateVideoSourceEnabledResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	enabled: boolean;
	message: string;
}

// 更新视频源扫描已删除视频设置请求类型
export interface UpdateVideoSourceScanDeletedRequest {
	scan_deleted_videos?: boolean;
	scan_deleted_videos_once?: boolean;
}

// 更新视频源扫描已删除视频设置响应类型
export interface UpdateVideoSourceScanDeletedResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	scan_deleted_videos: boolean;
	scan_deleted_videos_once: boolean;
	message: string;
}

// 重设视频源路径请求类型
export interface ResetVideoSourcePathRequest {
	new_path: string;
	apply_rename_rules?: boolean;
	clean_empty_folders?: boolean;
}

// 重设视频源路径响应类型
export interface ResetVideoSourcePathResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	old_path: string;
	new_path: string;
	moved_files_count: number;
	updated_videos_count: number;
	cleaned_folders_count: number;
	message: string;
}

// 更新投稿源选中视频列表响应类型
export interface UpdateSubmissionSelectedVideosResponse {
	success: boolean;
	source_id: number;
	selected_count: number;
	message: string;
}

// 更新关键词过滤器请求类型（支持双列表模式）
export interface UpdateKeywordFiltersRequest {
	blacklist_keywords?: string[]; // 黑名单关键词列表（匹配的视频将被排除）
	whitelist_keywords?: string[]; // 白名单关键词列表（只下载匹配的视频）
	case_sensitive?: boolean; // 是否区分大小写
	min_duration_seconds?: number; // 最短时长（秒）
	max_duration_seconds?: number; // 最长时长（秒）
	published_after?: string; // 投稿起始日期（YYYY-MM-DD，含当天）
	published_before?: string; // 投稿截止日期（YYYY-MM-DD，含当天）
	// 向后兼容的旧字段
	keyword_filters?: string[]; // 【已废弃】关键词过滤器列表
	keyword_filter_mode?: KeywordFilterMode; // 【已废弃】关键词过滤模式
}

// 更新关键词过滤器响应类型（支持双列表模式）
export interface UpdateKeywordFiltersResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	blacklist_count: number; // 黑名单关键词数量
	whitelist_count: number; // 白名单关键词数量
	message: string;
}

// 获取关键词过滤器响应类型（支持双列表模式）
export interface GetKeywordFiltersResponse {
	success: boolean;
	source_id: number;
	source_type: string;
	blacklist_keywords: string[]; // 黑名单关键词列表
	whitelist_keywords: string[]; // 白名单关键词列表
	case_sensitive: boolean; // 是否区分大小写
	min_duration_seconds?: number; // 最短时长（秒）
	max_duration_seconds?: number; // 最长时长（秒）
	published_after?: string; // 投稿起始日期（YYYY-MM-DD，含当天）
	published_before?: string; // 投稿截止日期（YYYY-MM-DD，含当天）
	// 向后兼容的旧字段
	keyword_filters: string[]; // 【已废弃】关键词过滤器列表
	keyword_filter_mode?: string; // 【已废弃】关键词过滤模式
}

// 验证正则表达式请求类型
export interface ValidateRegexRequest {
	pattern: string;
}

// 验证正则表达式响应类型
export interface ValidateRegexResponse {
	valid: boolean;
	pattern: string;
	error?: string;
}

// 更新凭证请求类型
export interface UpdateCredentialRequest {
	sessdata: string;
	bili_jct: string;
	buvid3: string;
	dedeuserid: string;
	ac_time_value?: string;
}

// 更新凭证响应类型
export interface UpdateCredentialResponse {
	success: boolean;
	message: string;
}

export interface CredentialFieldStatus {
	has_credential: boolean;
	sessdata_len: number;
	bili_jct_len: number;
	buvid3_len: number;
	dedeuserid_len: number;
	ac_time_value_len: number;
	has_buvid4: boolean;
	has_dedeuserid_ckmd5: boolean;
}

export interface CredentialRefreshTestRequest {
	force?: boolean;
}

export interface CredentialRefreshTestResponse {
	success: boolean;
	message: string;
	stage: string;
	error_type?: string | null;
	should_retry: boolean;
	diagnosis: string;
	details?: string | null;
	credential_fields: CredentialFieldStatus;
}

// 初始设置检查响应类型
export interface InitialSetupCheckResponse {
	needs_setup: boolean;
	has_auth_token: boolean;
	has_credential: boolean;
}

// 任务控制响应类型
export interface TaskControlResponse {
	success: boolean;
	message: string;
	is_paused: boolean;
}

// 任务控制状态响应类型
export interface TaskControlStatusResponse {
	is_paused: boolean;
	is_scanning: boolean;
	message: string;
}

// 视频播放信息响应类型
export interface VideoPlayInfoResponse {
	success: boolean;
	message?: string;
	video_streams: VideoStreamInfo[];
	audio_streams: AudioStreamInfo[];
	subtitle_streams: SubtitleStreamInfo[];
	video_title: string;
	video_duration?: number;
	video_quality_description: string;
	video_bvid?: string;
	bilibili_url?: string;
}

// 视频BVID信息响应类型
export interface VideoBvidResponse {
	bvid: string;
	title: string;
	bilibili_url: string;
}

// 视频流信息类型
export interface VideoStreamInfo {
	url: string;
	backup_urls: string[];
	quality: number;
	quality_description: string;
	codecs: string;
	container?: string;
	width?: number;
	height?: number;
}

// 音频流信息类型
export interface AudioStreamInfo {
	url: string;
	backup_urls: string[];
	quality: number;
	quality_description: string;
}

// 字幕信息类型
export interface SubtitleStreamInfo {
	language: string;
	language_doc: string;
	url: string;
}

// 验证收藏夹响应类型
export interface ValidateFavoriteResponse {
	valid: boolean;
	fid: number;
	title: string;
	message: string;
}

// UP主投稿视频信息类型
export interface SubmissionVideoInfo {
	title: string;
	bvid: string;
	author?: string;
	description: string;
	cover: string;
	pubtime: string;
	view: number;
	danmaku: number;
	duration: number;
}

// 获取UP主投稿列表请求类型
export interface SubmissionVideosRequest {
	up_id: string;
	page?: number;
	page_size?: number;
	keyword?: string; // 搜索关键词
}

// 获取UP主投稿列表响应类型
export interface SubmissionVideosResponse {
	videos: SubmissionVideoInfo[];
	total: number;
	page: number;
	page_size: number;
}

// 仪表盘响应类型
export interface DashBoardResponse {
	enabled_favorites: number;
	enabled_collections: number;
	enabled_submissions: number;
	enabled_bangumi: number;
	/** 已启用的课程（pugv）源数量 */
	enabled_pugv: number;
	/** 已启用的漫画源数量 */
	enabled_manga: number;
	enable_watch_later: boolean;
	total_favorites: number;
	total_collections: number;
	total_submissions: number;
	total_bangumi: number;
	/** 课程（pugv）源总数 */
	total_pugv: number;
	/** 漫画源总数 */
	total_manga: number;
	total_watch_later: number;
	enabled_youtube_sources: number;
	total_youtube_sources: number;
	enabled_douyin_sources: number;
	total_douyin_sources: number;
	enabled_douyin_authors: number;
	total_douyin_authors: number;
	enabled_douyin_liked: number;
	total_douyin_liked: number;
	enabled_douyin_collections: number;
	total_douyin_collections: number;
	enabled_douyin_watch_later: number;
	total_douyin_watch_later: number;
	enabled_douyin_theaters: number;
	total_douyin_theaters: number;
	enabled_douyin_series: number;
	total_douyin_series: number;
	enabled_douyin_mixes: number;
	total_douyin_mixes: number;
	enabled_tiktok_sources: number;
	total_tiktok_sources: number;
	enabled_tiktok_authors: number;
	total_tiktok_authors: number;
	enabled_tiktok_liked: number;
	total_tiktok_liked: number;
	enabled_tiktok_collections: number;
	total_tiktok_collections: number;
	enabled_youtube_subscriptions: number;
	total_youtube_subscriptions: number;
	enabled_youtube_channels: number;
	total_youtube_channels: number;
	enabled_youtube_playlists: number;
	total_youtube_playlists: number;
	enabled_youtube_liked: number;
	total_youtube_liked: number;
	enabled_youtube_watch_later: number;
	total_youtube_watch_later: number;
	videos_by_day: DayCountPair[];
	youtube_videos_by_day: DayCountPair[];
	douyin_videos_by_day: DayCountPair[];
	tiktok_videos_by_day: DayCountPair[];
	monitoring_status: MonitoringStatus;
}

// 监听状态类型
export interface MonitoringStatus {
	total_sources: number;
	active_sources: number;
	inactive_sources: number;
	last_scan_time: string | null;
	next_scan_time: string | null;
	is_scanning: boolean;
}

// 每日视频计数类型
export interface DayCountPair {
	day: string;
	cnt: number;
}

// 系统信息类型
export interface SysInfo {
	total_memory: number;
	used_memory: number;
	process_memory: number;
	used_cpu: number;
	process_cpu: number;
	total_disk: number;
	available_disk: number;
}

// 任务状态类型
export interface TaskStatus {
	is_running: boolean;
	last_run?: string;
	last_finish?: string;
	next_run?: string;
}

// 首页「正在下载」实时进度
export interface DownloadProgressItem {
	key: string;
	platform: 'bilibili' | 'youtube' | 'douyin' | 'tiktok';
	title: string;
	phase: string;
	file_name: string;
	downloaded_bytes: number;
	total_bytes: number;
	speed_bps: number;
	eta_seconds: number | null;
	started_at: string;
}

// 首页最新入库
export interface LatestIngestItem {
	video_id: number;
	video_name: string;
	upper_name: string;
	path: string;
	ingested_at: string;
	download_speed_bps: number | null;
	status: 'success' | 'failed' | 'deleted' | 'pending';
	series_name: string | null; // 番剧系列名称（从share_copy的《》中提取）
	platform: 'bilibili' | 'youtube' | 'douyin' | 'tiktok'; // 视频平台
}

export interface LatestIngestResponse {
	items: LatestIngestItem[];
}

// beta 镜像更新检查响应
export interface BetaImageUpdateStatusResponse {
	update_available: boolean;
	release_channel?: string;
	checked_tag?: string;
	local_built_at?: string;
	remote_pushed_at?: string;
	checked_at?: string;
	error?: string;
}

// 网络代理连通性测试结果
export interface TestProxyResponse {
	success: boolean;
	latency_ms: number;
	status?: number | null;
	error?: string | null;
}

// ===== 数据库管理 =====

export interface DatabaseTableStat {
	table: string;
	rows: number;
	label: string;
}

export interface DatabaseStatusCount {
	status: string;
	count: number;
}

export interface DatabaseStatusResponse {
	path: string;
	db_size_bytes: number;
	wal_size_bytes: number;
	reclaimable_bytes: number;
	tables: DatabaseTableStat[];
	youtube_video_status: DatabaseStatusCount[];
}

export type DatabaseMaintenanceAction =
	| 'clear_image_cache'
	| 'clear_ai_history'
	| 'clear_queue_history'
	| 'clean_orphans'
	| 'vacuum'
	| 'backup'
	| 'clean_logs';

export interface DatabaseMaintenanceResponse {
	success: boolean;
	message: string;
	removed_rows?: number | null;
	backup_path?: string | null;
	backup_size_bytes?: number | null;
	size_before_bytes?: number | null;
	size_after_bytes?: number | null;
}

export interface DatabaseBackupInfo {
	name: string;
	path: string;
	size_bytes: number;
	created_at: string;
	is_import: boolean;
}

export interface DatabaseBackupListResponse {
	backups: DatabaseBackupInfo[];
}

export interface DatabaseRestoreResponse {
	success: boolean;
	message: string;
	backup_name?: string | null;
	restart_required: boolean;
}

// 清理下载暂存残留响应
export interface StagingCleanupResponse {
	removed_files: number;
	removed_bytes: number;
	cleaned_roots: string[];
}
