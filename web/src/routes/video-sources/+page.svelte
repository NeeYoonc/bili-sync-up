<script lang="ts">
	import { onDestroy, onMount } from 'svelte';
	import { Card, CardContent, CardHeader, CardTitle } from '$lib/components/ui/card/index.js';
	import { Button } from '$lib/components/ui/button/index.js';
	import { Badge } from '$lib/components/ui/badge/index.js';
	import { Input } from '$lib/components/ui/input';
	import { Label } from '$lib/components/ui/label';
	import { Switch } from '$lib/components/ui/switch';
	import { CustomSelect } from '$lib/components/ui/select';
	import * as AlertDialog from '$lib/components/ui/alert-dialog';
	import * as Tabs from '$lib/components/ui/tabs';
	import { setBreadcrumb } from '$lib/stores/breadcrumb';
	import { toast } from 'svelte-sonner';
	import api from '$lib/api';
	import { VIDEO_SOURCES, type VideoSourceType } from '$lib/consts';
	import { videoSourceStore, setVideoSources } from '$lib/stores/video-source';
	import { runRequest } from '$lib/utils/request.js';
	import { IsMobile } from '$lib/hooks/is-mobile.svelte.js';
	import DeleteVideoSourceDialog from '$lib/components/delete-video-source-dialog.svelte';
	import ResetPathDialog from '$lib/components/reset-path-dialog.svelte';
	import SubmissionSelectionDialog from '$lib/components/submission-selection-dialog.svelte';
	import KeywordFilterDialog from '$lib/components/keyword-filter-dialog.svelte';
	import AiPromptDialog from '$lib/components/ai-prompt-dialog.svelte';
	import FilterOptionEditor from '$lib/components/filter-option-editor.svelte';
	import SectionHeader from '$lib/components/section-header.svelte';
	import Loading from '$lib/components/ui/Loading.svelte';
	import SelectAllButton from '$lib/components/select-all-button.svelte';
	import EmptyState from '$lib/components/empty-state.svelte';
	import AiRenameHistoryDialog from '$lib/components/ai-rename-history-dialog.svelte';
	import type {
		AudioQuality,
		ConfigResponse,
		FilterOption,
		VideoCodec,
		VideoQuality,
		VideoSource,
		VideoSourcesResponse,
		YouTubeSource
	} from '$lib/types';

	// 图标导入
	import PlusIcon from '@lucide/svelte/icons/plus';
	import PowerIcon from '@lucide/svelte/icons/power';
	import FolderOpenIcon from '@lucide/svelte/icons/folder-open';
	import TrashIcon from '@lucide/svelte/icons/trash-2';
	import RotateCcwIcon from '@lucide/svelte/icons/rotate-ccw';
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
	import ListVideoIcon from '@lucide/svelte/icons/list-video';
	import FilterIcon from '@lucide/svelte/icons/filter';
	import MusicIcon from '@lucide/svelte/icons/music';
	import FileAudioIcon from '@lucide/svelte/icons/file-audio';
	import FolderSyncIcon from '@lucide/svelte/icons/folder-sync';
	import ImageIcon from '@lucide/svelte/icons/image';
	import ListTreeIcon from '@lucide/svelte/icons/list-tree';
	import LayersIcon from '@lucide/svelte/icons/layers';
	import MessageSquareTextIcon from '@lucide/svelte/icons/message-square-text';
	import SubtitlesIcon from '@lucide/svelte/icons/subtitles';
	import LanguagesIcon from '@lucide/svelte/icons/languages';
	import ActivityIcon from '@lucide/svelte/icons/activity';
	import BatteryChargingIcon from '@lucide/svelte/icons/battery-charging';
	import SparklesIcon from '@lucide/svelte/icons/sparkles';
	import HistoryIcon from '@lucide/svelte/icons/history';
	import SlidersHorizontalIcon from '@lucide/svelte/icons/sliders-horizontal';
	import HeartIcon from '@lucide/svelte/icons/heart';
	import UserIcon from '@lucide/svelte/icons/user';
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import { resolve } from '$app/paths';
	import { formatCompactTimestampOrFallback } from '$lib/utils/timezone';
	import { buildAuthenticatedStreamUrl } from '$lib/utils/live-stream';
	import { createManagedEventSource } from '$lib/utils/live-event-source';
	import { SvelteMap, SvelteSet } from 'svelte/reactivity';

	const DEFAULT_AI_SUBTITLE_LANGUAGE = 'zh-CN';
	const AI_SUBTITLE_LANGUAGE_OPTIONS = [
		{ value: 'zh-CN', label: '中文' },
		{ value: 'zh-CN+en', label: '中文 + 英语（双语）' },
		{ value: 'en-US', label: '英语' },
		{ value: 'ja-JP', label: '日语' },
		{ value: 'ko-KR', label: '韩语' }
	];
	const VALID_VIDEO_QUALITIES = new Set<VideoQuality>([
		'Quality360p',
		'Quality480p',
		'Quality720p',
		'Quality1080p',
		'Quality1080pPLUS',
		'Quality1080p60',
		'Quality4k',
		'QualityHdr',
		'QualityDolby',
		'Quality8k'
	]);
	const VALID_AUDIO_QUALITIES = new Set<AudioQuality>([
		'Quality64k',
		'Quality132k',
		'QualityDolby',
		'QualityHiRES',
		'QualityDolbyBangumi',
		'Quality192k'
	]);
	const VALID_VIDEO_CODECS = new Set<VideoCodec>(['AVC', 'HEV', 'AV1']);
	const DEFAULT_FILTER_OPTION: FilterOption = {
		video_max_quality: 'Quality8k',
		video_min_quality: 'Quality360p',
		audio_max_quality: 'QualityHiRES',
		audio_min_quality: 'Quality64k',
		codecs: ['AVC', 'HEV', 'AV1'],
		no_dolby_video: false,
		no_dolby_audio: false,
		no_hdr: false,
		no_hires: false,
		prefer_douyin_original: true
	};
	const YOUTUBE_SOURCE_SECTIONS = {
		YOUTUBE_SUBSCRIPTIONS: {
			type: 'youtube',
			youtubeSourceType: 'subscriptions',
			title: '订阅动态',
			icon: ActivityIcon
		},
		YOUTUBE_CHANNEL: {
			type: 'youtube',
			youtubeSourceType: 'channel',
			title: '频道投稿',
			icon: UserIcon
		},
		YOUTUBE_PLAYLIST: {
			type: 'youtube',
			youtubeSourceType: 'playlist',
			title: '播放列表 / 收藏',
			icon: ListTreeIcon
		},
		YOUTUBE_LIKED: {
			type: 'youtube',
			youtubeSourceType: 'liked',
			title: '喜欢的视频',
			icon: HeartIcon
		},
		YOUTUBE_WATCH_LATER: {
			type: 'youtube',
			youtubeSourceType: 'watch_later',
			title: '稍后再看',
			icon: HistoryIcon
		}
	} as const;
	const TIKTOK_SOURCE_SECTIONS = {
		TIKTOK_AUTHOR: {
			type: 'tiktok',
			youtubeSourceType: 'tiktok',
			title: 'TikTok 作者',
			icon: UserIcon
		},
		TIKTOK_FAVORITE: {
			type: 'tiktok',
			youtubeSourceType: 'tiktok_favorite',
			title: '我的喜欢',
			icon: HeartIcon
		},
		TIKTOK_COLLECTION: {
			type: 'tiktok',
			youtubeSourceType: 'tiktok_collection',
			title: '收藏夹',
			icon: ListTreeIcon
		}
	} as const;
	const DOUYIN_SOURCE_SECTIONS = {
		DOUYIN_AUTHOR: {
			type: 'douyin',
			youtubeSourceType: 'douyin',
			title: '作者投稿',
			icon: UserIcon
		},
		DOUYIN_MIX: {
			type: 'douyin',
			youtubeSourceType: 'douyin_mix',
			title: '合集',
			icon: LayersIcon
		},
		DOUYIN_LIKED: {
			type: 'douyin',
			youtubeSourceType: 'douyin_liked',
			title: '我的喜欢',
			icon: HeartIcon
		},
		DOUYIN_COLLECTION: {
			type: 'douyin',
			youtubeSourceType: 'douyin_collection',
			title: '收藏夹',
			icon: ListTreeIcon
		},
		DOUYIN_WATCH_LATER: {
			type: 'douyin',
			youtubeSourceType: 'douyin_watch_later',
			title: '稍后再看',
			icon: HistoryIcon
		},
		DOUYIN_THEATER: {
			type: 'douyin',
			youtubeSourceType: 'douyin_theater',
			title: '放映厅',
			icon: ListVideoIcon
		},
		DOUYIN_SERIES: {
			type: 'douyin',
			youtubeSourceType: 'douyin_series',
			title: '短剧',
			icon: ListTreeIcon
		}
	} as const;

	let loading = false;
	let platformTab: 'youtube' | 'douyin' | 'tiktok' | 'bilibili' = 'bilibili';
	let bulkUpdating = false;
	const videoSourcesStream = createManagedEventSource();
	let youtubeRefreshTimer: ReturnType<typeof setInterval> | null = null;
	const queuedDeleteNoticeMap = new SvelteMap<
		string,
		{ sourceType: VideoSourceType; sourceId: number; sourceName: string }
	>();

	// 响应式相关
	const isMobileQuery = new IsMobile();
	// let isTablet: boolean = false; // 未使用，已注释
	// $: isTablet = innerWidth >= 768 && innerWidth < 1024; // md断点 - 未使用

	// 折叠状态管理 - 默认所有分类都是折叠状态
	let collapsedSections: Record<string, boolean> = {};

	// 批量操作状态（按分类）
	let bulkModeSections: Record<string, boolean> = {};
	let bulkSelectedIds: Record<string, SvelteSet<number>> = {};
	const retryingChargeVideoSources = new SvelteSet<string>();

	// 删除对话框状态
	let showDeleteDialog = false;
	let deleteSourceInfo = {
		type: '',
		id: 0,
		name: ''
	};

	// 路径重设对话框状态
	let showResetPathDialog = false;
	let resetPathSourceInfo = {
		type: '',
		id: 0,
		name: '',
		currentPath: ''
	};

	// 投稿选择对话框状态
	let showSubmissionSelectionDialog = false;
	let submissionSelectionInfo = {
		id: 0,
		upperId: 0,
		upperName: '',
		selectedVideos: [] as string[]
	};

	// 关键词过滤对话框状态
	let showKeywordFilterDialog = false;
	let keywordFilterInfo = {
		type: '',
		id: 0,
		name: ''
	};

	// 源级流过滤/码率设置对话框状态
	let showFilterOptionDialog = false;
	let filterOptionInfo = {
		type: '',
		id: 0,
		name: ''
	};
	let filterOptionDraft: FilterOption = {
		...DEFAULT_FILTER_OPTION,
		codecs: [...DEFAULT_FILTER_OPTION.codecs]
	};
	let filterOptionInheritGlobal = true;
	let filterOptionSaving = false;

	// AI提示词对话框状态
	let showAiPromptDialog = false;
	let aiPromptInfo = {
		type: '',
		id: 0,
		name: '',
		videoPrompt: '',
		audioPrompt: '',
		aiRename: false,
		enableMultiPage: false,
		enableCollection: false,
		enableBangumi: false,
		renameParentDir: false
	};

	// AI批量重命名历史对话框状态
	let showAiRenameHistoryDialog = false;
	let aiRenameHistoryInfo = {
		type: '',
		id: 0,
		name: '',
		videoPrompt: '',
		audioPrompt: '',
		enableMultiPage: false,
		enableCollection: false,
		enableBangumi: false,
		renameParentDir: false
	};

	function normalizeBeijingDateTime(value: string | null | undefined): string | null {
		if (!value || value === '1970-01-01 00:00:00') return null;
		if (/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}$/.test(value)) {
			return `${value.replace(' ', 'T')}+08:00`;
		}
		return value;
	}

	function formatLatestVideoTime(value: string | null | undefined): string {
		const normalized = normalizeBeijingDateTime(value);
		return formatCompactTimestampOrFallback(normalized, 'Asia/Shanghai', value ?? '-');
	}

	function getLatestVideoAgeDays(value: string | null | undefined): number | null {
		const normalized = normalizeBeijingDateTime(value);
		if (!normalized) return null;

		const timestamp = new Date(normalized).getTime();
		if (Number.isNaN(timestamp)) return null;

		const diffMs = Date.now() - timestamp;
		if (diffMs <= 0) return 0;
		return Math.floor(diffMs / (1000 * 60 * 60 * 24));
	}

	function getLatestVideoTimeBadgeClass(value: string | null | undefined): string {
		const ageDays = getLatestVideoAgeDays(value);
		if (ageDays === null) {
			return 'text-muted-foreground';
		}
		if (ageDays <= 7) {
			return 'border-green-200 bg-green-50 text-green-700 dark:border-green-800 dark:bg-green-950/20 dark:text-green-300';
		}
		if (ageDays <= 30) {
			return 'border-yellow-200 bg-yellow-50 text-yellow-700 dark:border-yellow-800 dark:bg-yellow-950/20 dark:text-yellow-300';
		}
		return 'border-red-200 bg-red-50 text-red-700 dark:border-red-800 dark:bg-red-950/20 dark:text-red-300';
	}

	function youtubeSourceToVideoSource(source: YouTubeSource): VideoSource {
		return {
			id: source.id,
			name: source.name,
			enabled: source.enabled,
			path: source.path,
			url: source.url,
			source_type: source.source_type,
			last_scan_at: source.last_scan_at,
			latest_row_at: source.last_scan_at,
			pending_count: source.pending_count,
			completed_count: source.completed_count,
			failed_count: source.failed_count,
			scan_deleted_videos: source.scan_deleted_videos,
			scan_deleted_videos_once: source.scan_deleted_videos_once,
			collection_aggregate_enabled: false,
			filter_option: source.filter_option,
			blacklist_keywords: source.blacklist_keywords,
			whitelist_keywords: source.whitelist_keywords,
			case_sensitive: source.case_sensitive,
			min_duration_seconds: source.min_duration_seconds ?? undefined,
			max_duration_seconds: source.max_duration_seconds ?? undefined,
			published_after: source.published_after ?? undefined,
			published_before: source.published_before ?? undefined,
			audio_only: source.audio_only,
			audio_only_m4a_only: source.audio_only_m4a_only,
			flat_folder: source.flat_folder,
			generate_image_post_video: source.generate_image_post_video,
			split_chapters_after_download: false,
			download_charge_videos: false,
			download_danmaku: source.download_danmaku,
			download_subtitle: source.download_subtitle,
			download_ai_subtitle: source.download_subtitle, // 外部源无独立 AI 字幕开关，随字幕开关降级回显
			ai_subtitle_language: source.ai_subtitle_language,
			ai_rename: source.ai_rename,
			ai_rename_video_prompt: source.ai_rename_video_prompt,
			ai_rename_audio_prompt: source.ai_rename_audio_prompt,
			ai_rename_enable_multi_page: source.ai_rename_enable_multi_page,
			ai_rename_enable_collection: source.ai_rename_enable_collection,
			ai_rename_enable_bangumi: source.ai_rename_enable_bangumi,
			ai_rename_rename_parent_dir: source.ai_rename_rename_parent_dir
		};
	}

	async function loadVideoSources(silent = false) {
		const response = await runRequest(
			async () => {
				const [bilibili, youtube, douyin, tiktok] = await Promise.all([
					api.getVideoSources(),
					api.getYouTubeSources(),
					api.getDouyinSources(),
					api.getTikTokSources()
				]);
				return {
					data: {
						...bilibili.data,
						youtube: youtube.data.map(youtubeSourceToVideoSource),
						douyin: douyin.data.map(youtubeSourceToVideoSource),
						tiktok: tiktok.data.map(youtubeSourceToVideoSource)
					} satisfies VideoSourcesResponse
				};
			},
			{
				setLoading: silent ? undefined : (value) => (loading = value),
				context: '加载视频源失败'
			}
		);
		if (!response) return;
		setVideoSources(response.data);
	}

	function buildVideoSourcesStreamUrl(): string | null {
		return buildAuthenticatedStreamUrl('/api/video-sources/live');
	}

	function sourceStillExists(
		sources: VideoSourcesResponse,
		sourceType: VideoSourceType,
		sourceId: number
	): boolean {
		return sources[sourceType]?.some((source) => source.id === sourceId) ?? false;
	}

	function markQueuedDeletePending(
		sourceType: VideoSourceType,
		sourceId: number,
		sourceName: string
	) {
		queuedDeleteNoticeMap.set(`${sourceType}:${sourceId}`, {
			sourceType,
			sourceId,
			sourceName
		});
	}

	function notifyCompletedQueuedDeletions(sources: VideoSourcesResponse) {
		for (const [key, pendingDelete] of queuedDeleteNoticeMap.entries()) {
			if (sourceStillExists(sources, pendingDelete.sourceType, pendingDelete.sourceId)) {
				continue;
			}

			queuedDeleteNoticeMap.delete(key);
			toast.success('删除完成', {
				description: `视频源「${pendingDelete.sourceName}」已从列表移除`
			});
		}
	}

	function stopVideoSourcesStream() {
		videoSourcesStream.stop();
	}

	function startVideoSourcesStream() {
		videoSourcesStream.start({
			url: buildVideoSourcesStreamUrl(),
			handlers: {
				sources: (event) => {
					try {
						const payload = JSON.parse(event.data) as VideoSourcesResponse;
						notifyCompletedQueuedDeletions(payload);
						setVideoSources({
							...payload,
							youtube: $videoSourceStore?.youtube ?? [],
							douyin: $videoSourceStore?.douyin ?? []
						});
					} catch (error) {
						console.error('解析视频源实时更新失败:', error);
					}
				}
			},
			onError: () => {
				console.warn('视频源实时更新连接异常，等待浏览器自动重连');
			}
		});
	}

	// B站合集/收藏夹/投稿源扫描策略配置（分批/自适应）
	let submissionScanBatchSize = '0';
	let submissionAdaptiveScan = false;
	let submissionAdaptiveMaxHours = '24';
	let submissionScanConfigLoading = false;
	let submissionScanConfigSaving = false;
	let showSubmissionScanConfigDialog = false;

	// 平台监控开关：paused_scan_platforms 为空数组表示四个平台都在监控中
	type PlatformKey = 'bilibili' | 'youtube' | 'douyin' | 'tiktok';
	const platformScanOptions: { key: PlatformKey; label: string }[] = [
		{ key: 'bilibili', label: 'B站' },
		{ key: 'youtube', label: 'YouTube' },
		{ key: 'douyin', label: '抖音' },
		{ key: 'tiktok', label: 'TikTok' }
	];
	let pausedScanPlatforms: PlatformKey[] = [];
	let platformScanSaving = false;

	// 模板里必须直接依赖这个派生状态：Svelte 传统响应式模式无法追踪函数体内读取的数组，
	// 直接调用 isPlatformPaused() 会导致保存后开关/徽标不刷新（用户表现为「关不掉」）。
	$: platformScanStates = platformScanOptions.map((platform) => ({
		...platform,
		paused: pausedScanPlatforms.includes(platform.key)
	}));

	function isPlatformKey(value: string): value is PlatformKey {
		return platformScanOptions.some((platform) => platform.key === value);
	}

	async function togglePlatformScan(key: PlatformKey, enabled: boolean) {
		if (platformScanSaving) return;

		const previous = pausedScanPlatforms;
		const wantPaused = !enabled;
		if (wantPaused === previous.includes(key)) {
			// 状态已经一致（例如连续点击/页面状态过期），不用发请求
			return;
		}
		const next = wantPaused
			? [...previous.filter((platform) => platform !== key), key]
			: previous.filter((platform) => platform !== key);
		pausedScanPlatforms = next;

		const result = await runRequest(() => api.updateConfig({ paused_scan_platforms: next }), {
			setLoading: (value) => (platformScanSaving = value),
			context: '保存平台监控设置失败'
		});
		if (!result) {
			// 请求失败：以服务端配置为准重新同步，避免本地状态和服务端不一致
			await loadSubmissionScanConfig();
			return;
		}
		if (result.data.success) {
			toast.success(result.data.message || '平台监控设置已保存');
			return;
		}
		// 后端返回「没有提供有效的配置更新」等成功外的结果：重新拉取服务端状态
		await loadSubmissionScanConfig();
		if (result.data.message && result.data.message !== '没有提供有效的配置更新') {
			toast.error('保存失败', { description: result.data.message });
		}
	}

	async function loadSubmissionScanConfig() {
		const response = await runRequest(() => api.getConfig(), {
			setLoading: (value) => (submissionScanConfigLoading = value),
			context: '加载B站源扫描策略失败'
		});
		if (!response) return;

		const cfg = response.data;
		pausedScanPlatforms = (cfg.paused_scan_platforms ?? []).filter(isPlatformKey);
		submissionScanBatchSize = String(cfg.submission_scan_batch_size ?? 0);
		submissionAdaptiveScan = Boolean(cfg.submission_adaptive_scan ?? false);
		submissionAdaptiveMaxHours = String(cfg.submission_adaptive_max_hours ?? 24);
	}

	async function saveSubmissionScanConfig() {
		const batchSize = Number(submissionScanBatchSize);
		const maxHours = Number(submissionAdaptiveMaxHours);

		if (!Number.isFinite(batchSize) || batchSize < 0) {
			toast.error('每轮扫描数量必须是非负数字');
			return;
		}
		if (!Number.isFinite(maxHours) || maxHours < 1) {
			toast.error('最大间隔必须大于等于 1 小时');
			return;
		}

		submissionScanConfigSaving = true;
		const result = await runRequest(
			() =>
				api.updateConfig({
					submission_scan_batch_size: batchSize,
					submission_adaptive_scan: submissionAdaptiveScan,
					submission_adaptive_max_hours: maxHours
				}),
			{ context: '保存B站源扫描策略失败' }
		);
		submissionScanConfigSaving = false;
		if (!result) return;

		if (result.data.success) {
			toast.success(result.data.message || '保存成功');
		} else {
			toast.error('保存失败', { description: result.data.message });
		}

		await loadSubmissionScanConfig();
	}

	async function openSubmissionScanConfigDialog() {
		showSubmissionScanConfigDialog = true;
		await loadSubmissionScanConfig();
	}

	type UpdateResult = { success: boolean; message: string };
	type SuccessToast = {
		title: string;
		description?: string;
		variant?: 'success' | 'info';
	};
	type SourceUpdater = (source: VideoSource) => VideoSource;

	function isQueuedMessage(message?: string | null): boolean {
		return message?.includes('加入队列') ?? false;
	}

	function normalizeAiSubtitleLanguage(language?: string | null): string {
		const normalized = language?.trim();
		return normalized || DEFAULT_AI_SUBTITLE_LANGUAGE;
	}

	function getAiSubtitleLanguageLabel(language?: string | null): string {
		const normalized = normalizeAiSubtitleLanguage(language);
		return (
			AI_SUBTITLE_LANGUAGE_OPTIONS.find((option) => option.value === normalized)?.label ??
			normalized
		);
	}

	function cloneFilterOption(option: FilterOption): FilterOption {
		return {
			...option,
			codecs: [...option.codecs]
		};
	}

	function normalizeVideoQuality(value: string | undefined, fallback: VideoQuality): VideoQuality {
		return value && VALID_VIDEO_QUALITIES.has(value as VideoQuality)
			? (value as VideoQuality)
			: fallback;
	}

	function normalizeAudioQuality(value: string | undefined, fallback: AudioQuality): AudioQuality {
		return value && VALID_AUDIO_QUALITIES.has(value as AudioQuality)
			? (value as AudioQuality)
			: fallback;
	}

	function normalizeVideoCodecs(values: string[] | undefined): VideoCodec[] {
		const codecs = values?.filter((codec): codec is VideoCodec =>
			VALID_VIDEO_CODECS.has(codec as VideoCodec)
		);
		return codecs && codecs.length > 0 ? codecs : [...DEFAULT_FILTER_OPTION.codecs];
	}

	function filterOptionFromConfig(config: ConfigResponse): FilterOption {
		return {
			video_max_quality: normalizeVideoQuality(
				config.video_max_quality,
				DEFAULT_FILTER_OPTION.video_max_quality
			),
			video_min_quality: normalizeVideoQuality(
				config.video_min_quality,
				DEFAULT_FILTER_OPTION.video_min_quality
			),
			audio_max_quality: normalizeAudioQuality(
				config.audio_max_quality,
				DEFAULT_FILTER_OPTION.audio_max_quality
			),
			audio_min_quality: normalizeAudioQuality(
				config.audio_min_quality,
				DEFAULT_FILTER_OPTION.audio_min_quality
			),
			codecs: normalizeVideoCodecs(config.codecs),
			no_dolby_video: config.no_dolby_video ?? DEFAULT_FILTER_OPTION.no_dolby_video,
			no_dolby_audio: config.no_dolby_audio ?? DEFAULT_FILTER_OPTION.no_dolby_audio,
			no_hdr: config.no_hdr ?? DEFAULT_FILTER_OPTION.no_hdr,
			no_hires: config.no_hires ?? DEFAULT_FILTER_OPTION.no_hires,
			prefer_douyin_original:
				config.prefer_douyin_original ?? DEFAULT_FILTER_OPTION.prefer_douyin_original
		};
	}

	function updateSourceInStore(sourceType: string, sourceId: number, updater: SourceUpdater) {
		videoSourceStore.update((sources) => {
			if (!sources) return sources;

			const key = sourceType as VideoSourceType;
			const sourceList = sources[key];
			if (!sourceList) return sources;

			let changed = false;
			const nextSourceList = sourceList.map((source) => {
				if (source.id !== sourceId) return source;
				changed = true;
				return updater(source);
			});

			return changed ? { ...sources, [key]: nextSourceList } : sources;
		});
	}

	function updateSourcesInStore(sourceType: string, sourceIds: number[], updater: SourceUpdater) {
		const targetIds = new Set(sourceIds);
		videoSourceStore.update((sources) => {
			if (!sources) return sources;

			const key = sourceType as VideoSourceType;
			const sourceList = sources[key];
			if (!sourceList) return sources;

			let changed = false;
			const nextSourceList = sourceList.map((source) => {
				if (!targetIds.has(source.id)) return source;
				changed = true;
				return updater(source);
			});

			return changed ? { ...sources, [key]: nextSourceList } : sources;
		});
	}

	function removeSourceFromStore(sourceType: string, sourceId: number) {
		videoSourceStore.update((sources) => {
			if (!sources) return sources;

			const key = sourceType as VideoSourceType;
			const sourceList = sources[key];
			if (!sourceList) return sources;

			const nextSourceList = sourceList.filter((source) => source.id !== sourceId);
			return nextSourceList.length === sourceList.length
				? sources
				: { ...sources, [key]: nextSourceList };
		});
	}

	async function updateAndApply<T extends UpdateResult>(
		action: () => Promise<{ data: T }>,
		{
			successToast,
			errorTitle = '设置更新失败',
			applyLocalUpdate
		}: {
			successToast?: (data: T) => SuccessToast;
			errorTitle?: string;
			applyLocalUpdate?: (data: T) => void;
		} = {}
	) {
		const result = await runRequest(action, { context: errorTitle });
		if (!result) return;

		if (!result.data.success) {
			toast.error(errorTitle, { description: result.data.message });
			return;
		}

		const toastInfo = successToast ? successToast(result.data) : { title: result.data.message };
		const showToast = toastInfo.variant === 'info' ? toast.info : toast.success;
		if (toastInfo.description) {
			showToast(toastInfo.title, { description: toastInfo.description });
		} else {
			showToast(toastInfo.title);
		}

		applyLocalUpdate?.(result.data);
	}

	function getSelectedSet(sectionKey: string) {
		return bulkSelectedIds[sectionKey] ?? new SvelteSet<number>();
	}

	function setSelectedSet(sectionKey: string, set: SvelteSet<number>) {
		bulkSelectedIds = { ...bulkSelectedIds, [sectionKey]: set };
	}

	function clearSelection(sectionKey: string) {
		const { [sectionKey]: removed, ...rest } = bulkSelectedIds;
		void removed;
		bulkSelectedIds = rest;
	}

	function toggleBulkMode(sectionKey: string) {
		const next = !(bulkModeSections[sectionKey] === true);
		bulkModeSections = { ...bulkModeSections, [sectionKey]: next };
		if (!next) {
			clearSelection(sectionKey);
		}
	}

	function toggleSelect(sectionKey: string, sourceId: number) {
		const current = getSelectedSet(sectionKey);
		const next = new SvelteSet(current);
		if (next.has(sourceId)) {
			next.delete(sourceId);
		} else {
			next.add(sourceId);
		}
		setSelectedSet(sectionKey, next);
	}

	function selectAll(sectionKey: string, sources: { id: number }[]) {
		setSelectedSet(sectionKey, new SvelteSet(sources.map((s) => s.id)));
	}

	function clearAll(sectionKey: string) {
		setSelectedSet(sectionKey, new SvelteSet());
	}

	async function bulkSetEnabled(sectionKey: string, sourceType: string, enabled: boolean) {
		const ids = Array.from(getSelectedSet(sectionKey));
		if (ids.length === 0) {
			toast.error('请先选择要操作的视频源');
			return;
		}

		bulkUpdating = true;
		let successCount = 0;
		const failed: { id: number; message: string }[] = [];

		for (const id of ids) {
			const result = await runRequest(() => api.updateVideoSourceEnabled(sourceType, id, enabled), {
				showErrorToast: false,
				onError: (error) => {
					console.error('批量更新失败:', error);
				}
			});

			if (!result) {
				failed.push({ id, message: '请求失败' });
				continue;
			}

			if (result.data.success) {
				successCount += 1;
			} else {
				failed.push({ id, message: result.data.message });
			}
		}

		const actionLabel = enabled ? '启用' : '禁用';
		if (failed.length === 0) {
			toast.success(`批量${actionLabel}成功`, { description: `共 ${successCount} 个视频源` });
		} else {
			const preview = failed
				.slice(0, 3)
				.map((item) => `#${item.id} ${item.message}`)
				.join('；');
			toast.error(`批量${actionLabel}完成（成功 ${successCount}，失败 ${failed.length}）`, {
				description: preview + (failed.length > 3 ? '…' : '')
			});
		}

		if (successCount > 0) {
			const failedIds = new Set(failed.map((item) => item.id));
			updateSourcesInStore(sourceType, ids, (source) =>
				failedIds.has(source.id) ? source : { ...source, enabled }
			);
		}
		clearSelection(sectionKey);
		bulkUpdating = false;
	}

	// 切换视频源启用状态
	async function handleToggleEnabled(
		sourceType: string,
		sourceId: number,
		currentEnabled: boolean,
		_sourceName: string // eslint-disable-line @typescript-eslint/no-unused-vars
	) {
		await updateAndApply(
			() => api.updateVideoSourceEnabled(sourceType, sourceId, !currentEnabled),
			{
				errorTitle: '操作失败',
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						enabled: data.enabled
					}));
				}
			}
		);
	}

	// 打开删除确认对话框
	function handleDeleteSource(sourceType: string, sourceId: number, sourceName: string) {
		deleteSourceInfo = {
			type: sourceType,
			id: sourceId,
			name: sourceName
		};
		showDeleteDialog = true;
	}

	// 打开路径重设对话框
	function handleResetPath(
		sourceType: string,
		sourceId: number,
		sourceName: string,
		currentPath: string
	) {
		resetPathSourceInfo = {
			type: sourceType,
			id: sourceId,
			name: sourceName,
			currentPath: currentPath
		};
		showResetPathDialog = true;
	}

	async function handleRetryChargeVideos(sourceType: string, sourceId: number) {
		const key = `${sourceType}:${sourceId}`;
		if (retryingChargeVideoSources.has(key)) return;

		retryingChargeVideoSources.add(key);
		try {
			const result = await runRequest(() => api.retryChargeVideosForSource(sourceType, sourceId), {
				context: '重试充电视频失败'
			});
			if (!result) return;

			const data = result.data;
			if (!data.success) {
				toast.error('重试充电视频失败', { description: data.message });
				return;
			}

			if (data.resetted) {
				toast.success('已重置充电视频', {
					description: `已重置 ${data.resetted_videos_count} 个视频、${data.resetted_pages_count} 个分页，后续由现有下载流程重试`
				});
			} else {
				toast.info('该视频源没有可重试的充电视频');
			}
		} finally {
			retryingChargeVideoSources.delete(key);
		}
	}

	// 切换扫描已删除视频设置
	async function handleToggleScanDeleted(
		sourceType: string,
		sourceId: number,
		currentScanDeleted: boolean
	) {
		const newScanDeleted = !currentScanDeleted;
		await updateAndApply(
			() => api.updateVideoSourceScanDeleted(sourceType, sourceId, newScanDeleted),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newScanDeleted ? '已持续启用扫描已删除视频' : '已关闭持续扫描已删除视频'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						scan_deleted_videos: data.scan_deleted_videos,
						scan_deleted_videos_once: data.scan_deleted_videos_once
					}));
				}
			}
		);
	}

	async function handleToggleScanDeletedOnce(
		sourceType: string,
		sourceId: number,
		currentScanDeletedOnce: boolean
	) {
		const newScanDeletedOnce = !currentScanDeletedOnce;
		await updateAndApply(
			() => api.updateVideoSourceScanDeletedOnce(sourceType, sourceId, newScanDeletedOnce),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newScanDeletedOnce
						? '已启用本轮扫描已删除视频，本轮成功扫描后会自动关闭'
						: '已取消本轮扫描已删除视频'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						scan_deleted_videos: data.scan_deleted_videos,
						scan_deleted_videos_once: data.scan_deleted_videos_once
					}));
				}
			}
		);
	}

	async function handleOpenFilterOptionDialog(sourceType: string, source: VideoSource) {
		filterOptionInfo = {
			type: sourceType,
			id: source.id,
			name: source.name
		};
		filterOptionInheritGlobal = !source.filter_option;
		filterOptionDraft = cloneFilterOption(source.filter_option ?? DEFAULT_FILTER_OPTION);
		showFilterOptionDialog = true;

		if (!source.filter_option) {
			const response = await runRequest(() => api.getConfig(), {
				context: '加载全局流过滤设置失败'
			});
			if (response) {
				filterOptionDraft = filterOptionFromConfig(response.data);
			}
		}
	}

	async function handleSaveFilterOption() {
		if (!filterOptionInheritGlobal && filterOptionDraft.codecs.length === 0) {
			toast.error('保存失败', { description: '至少保留一个编解码器' });
			return;
		}

		filterOptionSaving = true;
		const result = await runRequest(
			() =>
				api.updateVideoSourceDownloadOptions(filterOptionInfo.type, filterOptionInfo.id, {
					filter_option: filterOptionInheritGlobal ? null : cloneFilterOption(filterOptionDraft)
				}),
			{ context: '保存源级流过滤设置失败' }
		);
		filterOptionSaving = false;
		if (!result) return;

		if (!result.data.success) {
			toast.error('保存失败', { description: result.data.message });
			return;
		}

		updateSourceInStore(filterOptionInfo.type, filterOptionInfo.id, (source) => ({
			...source,
			filter_option: result.data.filter_option ?? null
		}));
		toast.success(filterOptionInheritGlobal ? '已恢复继承全局流过滤设置' : '已保存源级码率设置');
		showFilterOptionDialog = false;
	}

	// 切换仅下载音频设置
	async function handleToggleAudioOnly(
		sourceType: string,
		sourceId: number,
		currentAudioOnly: boolean
	) {
		const newAudioOnly = !currentAudioOnly;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					audio_only: newAudioOnly
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newAudioOnly ? '已启用仅下载音频模式' : '已禁用仅下载音频模式'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						audio_only: data.audio_only
					}));
				}
			}
		);
	}

	// 切换仅保留M4A设置
	async function handleToggleAudioOnlyM4aOnly(
		sourceType: string,
		sourceId: number,
		currentAudioOnlyM4aOnly: boolean
	) {
		const newAudioOnlyM4aOnly = !currentAudioOnlyM4aOnly;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					audio_only_m4a_only: newAudioOnlyM4aOnly
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newAudioOnlyM4aOnly ? '已启用仅保留M4A模式' : '已禁用仅保留M4A模式'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						audio_only_m4a_only: data.audio_only_m4a_only
					}));
				}
			}
		);
	}

	// 切换平铺目录设置
	async function handleToggleFlatFolder(
		sourceType: string,
		sourceId: number,
		currentFlatFolder: boolean
	) {
		const newFlatFolder = !currentFlatFolder;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					flat_folder: newFlatFolder
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newFlatFolder ? '已启用平铺目录模式' : '已禁用平铺目录模式'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						flat_folder: data.flat_folder
					}));
				}
			}
		);
	}

	// 切换图文作品是否额外合成幻灯片 MP4
	async function handleToggleGenerateImagePostVideo(
		sourceType: string,
		sourceId: number,
		currentGenerateImagePostVideo: boolean
	) {
		const nextGenerateImagePostVideo = !currentGenerateImagePostVideo;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					generate_image_post_video: nextGenerateImagePostVideo
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: nextGenerateImagePostVideo
						? '已启用图文作品合成视频'
						: '已关闭图文作品合成视频，后续仅保存原图与配乐'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						generate_image_post_video: data.generate_image_post_video ?? nextGenerateImagePostVideo
					}));
				}
			}
		);
	}

	// 切换分章下载设置
	async function handleToggleSplitChaptersAfterDownload(
		sourceType: string,
		sourceId: number,
		currentSplitChaptersAfterDownload: boolean
	) {
		const newSplitChaptersAfterDownload = !currentSplitChaptersAfterDownload;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					split_chapters_after_download: newSplitChaptersAfterDownload
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newSplitChaptersAfterDownload ? '已启用分章下载' : '已禁用分章下载'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						split_chapters_after_download: data.split_chapters_after_download
					}));
				}
			}
		);
	}

	// 切换充电视频媒体下载设置
	async function handleToggleDownloadChargeVideos(
		sourceType: string,
		sourceId: number,
		currentDownloadChargeVideos: boolean
	) {
		const newDownloadChargeVideos = !currentDownloadChargeVideos;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					download_charge_videos: newDownloadChargeVideos
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newDownloadChargeVideos ? '已启用充电视频下载' : '已禁用充电视频下载'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						download_charge_videos: data.download_charge_videos
					}));
				}
			}
		);
	}

	// 切换动态API（仅投稿源）
	async function handleToggleDynamicApi(sourceId: number, currentUseDynamicApi: boolean) {
		const newUseDynamicApi = !currentUseDynamicApi;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions('submission', sourceId, {
					use_dynamic_api: newUseDynamicApi
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newUseDynamicApi ? '已启用动态API' : '已关闭动态API'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore('submission', sourceId, (source) => ({
						...source,
						use_dynamic_api: data.use_dynamic_api
					}));
				}
			}
		);
	}

	// 切换下载弹幕设置
	async function handleToggleDownloadDanmaku(
		sourceType: string,
		sourceId: number,
		currentDownloadDanmaku: boolean
	) {
		const newDownloadDanmaku = !currentDownloadDanmaku;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					download_danmaku: newDownloadDanmaku
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newDownloadDanmaku ? '已启用弹幕下载' : '已禁用弹幕下载'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						download_danmaku: data.download_danmaku
					}));
				}
			}
		);
	}

	// 切换下载字幕设置
	async function handleToggleDownloadSubtitle(
		sourceType: string,
		sourceId: number,
		currentDownloadSubtitle: boolean
	) {
		const newDownloadSubtitle = !currentDownloadSubtitle;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					download_subtitle: newDownloadSubtitle
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newDownloadSubtitle ? '已启用字幕下载' : '已禁用字幕下载'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						download_subtitle: data.download_subtitle
					}));
				}
			}
		);
	}

	async function handleToggleDownloadAiSubtitle(
		sourceType: string,
		sourceId: number,
		currentDownloadAiSubtitle: boolean
	) {
		// 外部源没有独立的 AI 字幕开关（后端表也没有该列），请求会被忽略。
		// 提前拦截，避免弹出「设置成功」却什么都没变。
		if (isExternalSourceType(sourceType)) return;
		const newDownloadAiSubtitle = !currentDownloadAiSubtitle;
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					download_ai_subtitle: newDownloadAiSubtitle
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: newDownloadAiSubtitle ? '已启用 AI 字幕下载' : '已禁用 AI 字幕下载'
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						download_ai_subtitle: data.download_ai_subtitle,
						ai_subtitle_language: data.ai_subtitle_language
					}));
				}
			}
		);
	}

	async function handleUpdateAiSubtitleLanguage(
		sourceType: string,
		sourceId: number,
		language: string
	) {
		const nextLanguage = normalizeAiSubtitleLanguage(language);
		await updateAndApply(
			() =>
				api.updateVideoSourceDownloadOptions(sourceType, sourceId, {
					ai_subtitle_language: nextLanguage
				}),
			{
				successToast: () => ({
					title: '设置更新成功',
					description: `AI 字幕优先语言已设置为 ${getAiSubtitleLanguageLabel(nextLanguage)}`
				}),
				applyLocalUpdate: (data) => {
					// 外部源响应里的 download_ai_subtitle 是由 download_subtitle 降级来的，
					// 不能回写进 store，否则会污染（并不存在的）AI 字幕开关状态。
					updateSourceInStore(sourceType, sourceId, (source) => ({
						...source,
						download_ai_subtitle: isExternalSourceType(sourceType)
							? (source.download_ai_subtitle ?? true)
							: data.download_ai_subtitle,
						ai_subtitle_language: data.ai_subtitle_language
					}));
				}
			}
		);
	}

	// 打开AI提示词设置对话框
	function handleOpenAiPromptDialog(
		sourceType: string,
		sourceId: number,
		sourceName: string,
		currentAiRename: boolean,
		videoPrompt: string,
		audioPrompt: string,
		enableMultiPage: boolean,
		enableCollection: boolean,
		enableBangumi: boolean,
		renameParentDir: boolean
	) {
		aiPromptInfo = {
			type: sourceType,
			id: sourceId,
			name: sourceName,
			videoPrompt: videoPrompt || '',
			audioPrompt: audioPrompt || '',
			aiRename: currentAiRename,
			enableMultiPage: enableMultiPage || false,
			enableCollection: enableCollection || false,
			enableBangumi: enableBangumi || false,
			renameParentDir: renameParentDir || false
		};
		showAiPromptDialog = true;
	}

	// AI提示词保存后的回调
	async function handleAiPromptSave(
		event: CustomEvent<{
			videoPrompt: string;
			audioPrompt: string;
			aiRename: boolean;
			enableMultiPage: boolean;
			enableCollection: boolean;
			enableBangumi: boolean;
			renameParentDir: boolean;
		}>
	) {
		const detail = event.detail;
		updateSourceInStore(aiPromptInfo.type, aiPromptInfo.id, (source) => ({
			...source,
			ai_rename: detail.aiRename,
			ai_rename_video_prompt: detail.videoPrompt,
			ai_rename_audio_prompt: detail.audioPrompt,
			ai_rename_enable_multi_page: detail.enableMultiPage,
			ai_rename_enable_collection: detail.enableCollection,
			ai_rename_enable_bangumi: detail.enableBangumi,
			ai_rename_rename_parent_dir: detail.renameParentDir
		}));
	}

	// AI批量重命名历史文件 - 打开对话框
	function handleAiRenameHistory(
		sourceType: string,
		sourceId: number,
		sourceName: string,
		videoPrompt: string,
		audioPrompt: string,
		enableMultiPage: boolean,
		enableCollection: boolean,
		enableBangumi: boolean,
		renameParentDir: boolean
	) {
		aiRenameHistoryInfo = {
			type: sourceType,
			id: sourceId,
			name: sourceName,
			videoPrompt: videoPrompt || '',
			audioPrompt: audioPrompt || '',
			enableMultiPage: enableMultiPage || false,
			enableCollection: enableCollection || false,
			enableBangumi: enableBangumi || false,
			renameParentDir: renameParentDir || false
		};
		showAiRenameHistoryDialog = true;
	}

	// AI批量重命名完成后的回调
	function handleAiRenameHistoryComplete() {
		// 刷新视频源列表以显示最新状态（AI重命名已开启）
		updateSourceInStore(aiRenameHistoryInfo.type, aiRenameHistoryInfo.id, (source) => ({
			...source,
			ai_rename: true,
			ai_rename_video_prompt: aiRenameHistoryInfo.videoPrompt,
			ai_rename_audio_prompt: aiRenameHistoryInfo.audioPrompt,
			ai_rename_enable_multi_page: aiRenameHistoryInfo.enableMultiPage,
			ai_rename_enable_collection: aiRenameHistoryInfo.enableCollection,
			ai_rename_enable_bangumi: aiRenameHistoryInfo.enableBangumi,
			ai_rename_rename_parent_dir: aiRenameHistoryInfo.renameParentDir
		}));
	}

	// 确认删除
	async function handleConfirmDelete(event: CustomEvent<{ deleteLocalFiles: boolean }>) {
		const { deleteLocalFiles } = event.detail;

		await updateAndApply(
			() => api.deleteVideoSource(deleteSourceInfo.type, deleteSourceInfo.id, deleteLocalFiles),
			{
				errorTitle: '删除失败',
				successToast: (data) => {
					if (isQueuedMessage(data.message)) {
						return {
							title: '删除任务已入队',
							description:
								data.message +
								(deleteLocalFiles ? '，处理完成后会同步删除本地文件' : '，本地文件将保留'),
							variant: 'info'
						};
					}

					return {
						title: '删除成功',
						description: data.message + (deleteLocalFiles ? '，本地文件已删除' : '，本地文件已保留')
					};
				},
				applyLocalUpdate: (data) => {
					if (isQueuedMessage(data.message)) {
						markQueuedDeletePending(
							deleteSourceInfo.type as VideoSourceType,
							deleteSourceInfo.id,
							deleteSourceInfo.name
						);
						return;
					}
					removeSourceFromStore(deleteSourceInfo.type, deleteSourceInfo.id);
				}
			}
		);
	}

	// 取消删除
	function handleCancelDelete() {
		showDeleteDialog = false;
	}

	// 确认路径重设
	async function handleConfirmResetPath(
		event: CustomEvent<{
			new_path: string;
			apply_rename_rules?: boolean;
			clean_empty_folders?: boolean;
		}>
	) {
		const request = event.detail;

		await updateAndApply(
			() => api.resetVideoSourcePath(resetPathSourceInfo.type, resetPathSourceInfo.id, request),
			{
				errorTitle: '路径重设失败',
				successToast: (data) => ({
					title: '路径重设成功',
					description:
						data.message +
						(request.apply_rename_rules ? `，已移动 ${data.moved_files_count} 个文件` : '')
				}),
				applyLocalUpdate: (data) => {
					updateSourceInStore(resetPathSourceInfo.type, resetPathSourceInfo.id, (source) => ({
						...source,
						path: data.new_path
					}));
				}
			}
		);
	}

	// 取消路径重设
	function handleCancelResetPath() {
		showResetPathDialog = false;
	}

	// 打开投稿选择对话框
	function handleSelectSubmissionVideos(
		sourceId: number,
		upperId: number | undefined,
		upperName: string,
		selectedVideosJson: string | null | undefined
	) {
		if (!upperId) {
			toast.error('无法选择历史投稿', { description: '缺少 UP 主 ID' });
			return;
		}

		let selectedVideos: string[] = [];
		if (selectedVideosJson) {
			try {
				selectedVideos = JSON.parse(selectedVideosJson);
			} catch (e) {
				console.error('解析选中视频列表失败:', e);
			}
		}
		submissionSelectionInfo = {
			id: sourceId,
			upperId,
			upperName,
			selectedVideos
		};
		showSubmissionSelectionDialog = true;
	}

	// 确认投稿选择
	async function handleConfirmSubmissionSelection(event: CustomEvent<string[]>) {
		const selectedVideos = event.detail;
		try {
			const result = await api.updateSubmissionSelectedVideos(
				submissionSelectionInfo.id,
				selectedVideos
			);
			if (result.data.success) {
				toast.success('历史投稿选择已更新', {
					description: result.data.message
				});
				updateSourceInStore('submission', submissionSelectionInfo.id, (source) => ({
					...source,
					selected_videos: JSON.stringify(selectedVideos)
				}));
			} else {
				toast.error('更新失败', { description: result.data.message });
			}
		} catch (error: unknown) {
			console.error('更新投稿选择失败:', error);
			toast.error('更新失败', { description: (error as Error).message });
		}
	}

	// 取消投稿选择
	function handleCancelSubmissionSelection() {
		showSubmissionSelectionDialog = false;
	}

	// 打开关键词过滤对话框
	function handleOpenKeywordFilter(sourceType: string, sourceId: number, sourceName: string) {
		keywordFilterInfo = {
			type: sourceType,
			id: sourceId,
			name: sourceName
		};
		showKeywordFilterDialog = true;
	}

	function hasSourceKeywordFilters(source: VideoSource) {
		return (
			(source.keyword_filters?.length ?? 0) > 0 ||
			(source.blacklist_keywords?.length ?? 0) > 0 ||
			(source.whitelist_keywords?.length ?? 0) > 0 ||
			source.min_duration_seconds !== undefined ||
			source.max_duration_seconds !== undefined ||
			!!source.published_after ||
			!!source.published_before
		);
	}

	// 关键词保存成功
	function handleKeywordFilterSave(
		event: CustomEvent<{
			blacklistKeywords: string[];
			whitelistKeywords: string[];
			caseSensitive: boolean;
			minDurationSeconds: number | null;
			maxDurationSeconds: number | null;
			publishedAfter: string;
			publishedBefore: string;
		}>
	) {
		toast.success('关键词过滤器已更新');
		const detail = event.detail;
		updateSourceInStore(keywordFilterInfo.type, keywordFilterInfo.id, (source) => ({
			...source,
			blacklist_keywords: detail.blacklistKeywords,
			whitelist_keywords: detail.whitelistKeywords,
			case_sensitive: detail.caseSensitive,
			min_duration_seconds: detail.minDurationSeconds ?? undefined,
			max_duration_seconds: detail.maxDurationSeconds ?? undefined,
			published_after: detail.publishedAfter || undefined,
			published_before: detail.publishedBefore || undefined
		}));
	}

	// 取消关键词过滤
	function handleKeywordFilterCancel() {
		showKeywordFilterDialog = false;
	}

	// 切换折叠状态
	function toggleCollapse(sectionKey: string) {
		// 如果未设置，默认为折叠状态(true)，点击后变为展开状态(false)
		// 如果已设置，则切换状态
		if (collapsedSections[sectionKey] === undefined) {
			collapsedSections[sectionKey] = false; // 第一次点击展开
		} else {
			collapsedSections[sectionKey] = !collapsedSections[sectionKey];
		}
		collapsedSections = { ...collapsedSections };

		// 折叠时退出批量模式，避免误操作
		if (collapsedSections[sectionKey] !== false) {
			bulkModeSections = { ...bulkModeSections, [sectionKey]: false };
			clearSelection(sectionKey);
		}
	}

	function isExternalSourceType(sourceType: string): sourceType is 'youtube' | 'douyin' | 'tiktok' {
		return sourceType === 'youtube' || sourceType === 'douyin' || sourceType === 'tiktok';
	}

	function navigateToAddSource(
		platform: 'bilibili' | 'youtube' | 'douyin' | 'tiktok' = 'bilibili'
	) {
		const path = resolve('/add-source');
		goto(platform === 'bilibili' ? path : resolve(`/add-source?platform=${platform}`));
	}

	// 显式接收 tab 参数：legacy 模式下模板里的无参函数调用会被编译成 $.untrack(...)，
	// platformTab 不会成为 #each 的依赖，切换标签后列表不会重新计算（#351 引入的坑）。
	function computeSourceEntries(tab: 'youtube' | 'douyin' | 'tiktok' | 'bilibili') {
		return tab === 'youtube'
			? Object.entries(YOUTUBE_SOURCE_SECTIONS)
			: tab === 'douyin'
				? Object.entries(DOUYIN_SOURCE_SECTIONS)
				: tab === 'tiktok'
					? Object.entries(TIKTOK_SOURCE_SECTIONS)
					: Object.entries(VIDEO_SOURCES).filter(
							([, source]) => !isExternalSourceType(source.type)
						);
	}

	$: platformSourceEntries = computeSourceEntries(platformTab);

	// 显式依赖 $videoSourceStore 的响应式派生：legacy 模式下模板里直接调函数会被编译成
	// $.untrack(...)，函数内部读取的 $videoSourceStore 不会进入依赖；$: 语句里的依赖也只收集
	// 顶层标识符，不会跟进函数体。因此这里在 $: 中直接读取 $videoSourceStore，
	// 让 store 更新后各分区的 sources 列表与行内图标/徽标立即重算（#352/#363 同族坑）。
	function filterSourcesForSection(
		sources: VideoSource[],
		sourceConfig: {
			type: VideoSourceType;
			youtubeSourceType?: YouTubeSource['source_type'];
		}
	): VideoSource[] {
		if (!isExternalSourceType(sourceConfig.type) || !sourceConfig.youtubeSourceType) return sources;
		return sources.filter((source) => source.source_type === sourceConfig.youtubeSourceType);
	}

	$: sectionSources = Object.fromEntries(
		platformSourceEntries.map(([sourceKey, sourceConfig]) => [
			sourceKey,
			filterSourcesForSection($videoSourceStore?.[sourceConfig.type] ?? [], sourceConfig)
		])
	) as Record<string, VideoSource[]>;

	onMount(() => {
		const requestedPlatform = $page.url.searchParams.get('platform');
		platformTab =
			requestedPlatform === 'youtube'
				? 'youtube'
				: requestedPlatform === 'douyin'
					? 'douyin'
					: requestedPlatform === 'tiktok'
						? 'tiktok'
						: 'bilibili';
		setBreadcrumb([{ label: '视频源管理' }]);
		loadVideoSources();
		startVideoSourcesStream();
		loadSubmissionScanConfig();
		youtubeRefreshTimer = setInterval(() => {
			if (platformTab !== 'bilibili') void loadVideoSources(true);
		}, 5000);
	});

	onDestroy(() => {
		stopVideoSourcesStream();
		if (youtubeRefreshTimer) clearInterval(youtubeRefreshTimer);
	});
</script>

<svelte:head>
	<title>视频源管理 - Bili Sync-up</title>
</svelte:head>

<div class="space-y-6">
	<!-- 页面头部 -->
	<SectionHeader
		as="h1"
		title="视频源管理"
		description="统一管理 B 站、YouTube 与抖音视频源；所有来源共用下载调度、路径模板、质量设置和并发控制。"
		titleTooltip="管理和配置收藏夹、合集、投稿、番剧与稍后再看视频源"
		titleClass="font-bold {isMobileQuery.current ? 'text-xl' : 'text-2xl'}"
		descriptionClass="text-muted-foreground {isMobileQuery.current ? 'text-sm' : 'text-base'} mt-1"
	>
		{#snippet actions()}
			{#if platformTab === 'bilibili'}
				<Button
					onclick={() => navigateToAddSource('bilibili')}
					class="flex items-center gap-2 {isMobileQuery.current ? 'w-full' : 'w-auto'}"
					title="添加新的 B 站视频源"
				>
					<PlusIcon class="h-4 w-4" />
					添加 B 站视频源
				</Button>
			{:else if platformTab === 'youtube'}
				<Button
					onclick={() => navigateToAddSource('youtube')}
					class="flex items-center gap-2 {isMobileQuery.current ? 'w-full' : 'w-auto'}"
					title="添加新的 YouTube 视频源"
				>
					<PlusIcon class="h-4 w-4" />
					添加 YouTube 视频源
				</Button>
			{:else if platformTab === 'douyin'}
				<Button
					onclick={() => navigateToAddSource('douyin')}
					class="flex items-center gap-2 {isMobileQuery.current ? 'w-full' : 'w-auto'}"
					title="添加新的抖音视频源"
				>
					<PlusIcon class="h-4 w-4" />
					添加抖音视频源
				</Button>
			{:else}
				<Button
					onclick={() => navigateToAddSource('tiktok')}
					class="flex items-center gap-2 {isMobileQuery.current ? 'w-full' : 'w-auto'}"
					title="添加新的 TikTok 视频源"
				>
					<PlusIcon class="h-4 w-4" />
					添加 TikTok 视频源
				</Button>
			{/if}
		{/snippet}
	</SectionHeader>

	<!-- 平台监控：按平台暂停自动扫描；paused_scan_platforms 为空表示全部监控 -->
	<Card class="mb-6">
		<CardHeader>
			<CardTitle class="flex items-center gap-2">
				<ActivityIcon class="h-5 w-5" />
				平台监控
			</CardTitle>
			<p class="text-muted-foreground text-xs">
				按平台暂停自动扫描，不影响已添加的视频源和队列中已有的任务。
			</p>
		</CardHeader>
		<CardContent class="space-y-3">
			<div class="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
				{#each platformScanStates as platform (platform.key)}
					<div class="flex items-center justify-between gap-3 rounded-lg border p-3">
						<div class="space-y-1">
							<div class="flex items-center gap-2">
								<span class="text-sm font-medium">{platform.label}</span>
								<Badge variant={platform.paused ? 'secondary' : 'outline'} class="text-xs">
									{platform.paused ? '已暂停' : '监控中'}
								</Badge>
							</div>
							<div class="text-muted-foreground text-xs">
								{platform.paused ? '自动扫描已暂停' : '自动扫描进行中'}
							</div>
						</div>
						<Switch
							checked={!platform.paused}
							disabled={platformScanSaving}
							onCheckedChange={(checked: boolean) => togglePlatformScan(platform.key, checked)}
							aria-label={`${platform.label}自动监控`}
						/>
					</div>
				{/each}
			</div>
			<p class="text-muted-foreground text-xs">
				关闭某平台的监控后，程序不再自动扫描该平台的新内容，也不会自动下载该平台的待处理视频；重新打开后下一轮扫描自动继续。
			</p>
		</CardContent>
	</Card>

	<Tabs.Root bind:value={platformTab}>
		<Tabs.List class="grid w-full max-w-xl grid-cols-4">
			<Tabs.Trigger value="bilibili">B 站视频源</Tabs.Trigger>
			<Tabs.Trigger value="youtube">YouTube 视频源</Tabs.Trigger>
			<Tabs.Trigger value="douyin">抖音视频源</Tabs.Trigger>
			<Tabs.Trigger value="tiktok">TikTok 视频源</Tabs.Trigger>
		</Tabs.List>

		<div class="mt-6">
			{#if loading}
				<Loading />
			{:else}
				{#if platformTab === 'bilibili'}
					<Card class="mb-6">
						<CardContent class="pt-6">
							<div class="flex flex-col gap-3 md:flex-row md:items-center md:justify-between">
								<div class="space-y-1">
									<div
										class="text-sm font-semibold"
										title="配置合集、收藏夹和UP主投稿源的分批扫描与自适应扫描策略"
									>
										B站源扫描优化
									</div>
									<div class="text-muted-foreground text-xs">
										分批扫描覆盖合集、收藏夹和UP主投稿源；新源优先，其余按最久未扫描顺序轮转。自适应会对长期无更新的源逐步降频。
									</div>
									<div class="text-muted-foreground text-xs">
										当前：每轮 {Number(submissionScanBatchSize) === 0
											? '不限'
											: submissionScanBatchSize} 个 · 自适应 {submissionAdaptiveScan
											? '已开启'
											: '已关闭'}
										· 最大间隔 {submissionAdaptiveMaxHours || '24'} 小时
									</div>
								</div>

								<div class="flex items-center gap-2 md:justify-end">
									<Button
										size="sm"
										variant="outline"
										disabled={submissionScanConfigSaving}
										onclick={loadSubmissionScanConfig}
									>
										刷新
									</Button>
									<Button
										size="sm"
										disabled={submissionScanConfigSaving}
										onclick={openSubmissionScanConfigDialog}
									>
										弹窗配置
									</Button>
								</div>
							</div>
						</CardContent>
					</Card>
				{/if}
				<div class="grid gap-6">
					{#each platformSourceEntries as [sourceKey, sourceConfig] (sourceKey)}
						{@const sources = sectionSources[sourceKey] ?? []}
						<Card>
							<CardHeader class="cursor-pointer" onclick={() => toggleCollapse(sourceKey)}>
								<CardTitle
									class="flex items-center gap-2"
									title={`展开或收起${sourceConfig.title}列表`}
								>
									{#if collapsedSections[sourceKey] !== false}
										<ChevronRightIcon class="text-muted-foreground h-4 w-4" />
									{:else}
										<ChevronDownIcon class="text-muted-foreground h-4 w-4" />
									{/if}
									<sourceConfig.icon class="h-5 w-5" />
									{sourceConfig.title}
									<Badge variant="outline" class="ml-auto">
										{sources?.length || 0} 个
									</Badge>
								</CardTitle>
							</CardHeader>
							{#if collapsedSections[sourceKey] === false}
								<CardContent>
									{#if sources && sources.length > 0}
										{@const bulkMode = bulkModeSections[sourceKey] === true}
										{@const selectedSet = bulkSelectedIds[sourceKey] ?? new SvelteSet<number>()}

										<div
											class="mb-3 flex flex-wrap items-center gap-2 {isMobileQuery.current
												? 'justify-between'
												: ''}"
										>
											<Button
												size="sm"
												variant="outline"
												disabled={bulkUpdating}
												onclick={() => toggleBulkMode(sourceKey)}
											>
												{bulkMode ? '退出批量' : '批量操作'}
											</Button>

											{#if bulkMode}
												<span class="text-muted-foreground text-sm">
													已选 {selectedSet.size} / {sources.length}
												</span>

												<div class="ml-auto flex flex-wrap items-center gap-2">
													<SelectAllButton
														disabled={bulkUpdating}
														onclick={() => selectAll(sourceKey, sources)}
														className="text-sm"
													/>
													<Button
														size="sm"
														variant="outline"
														disabled={bulkUpdating || selectedSet.size === 0}
														onclick={() => clearAll(sourceKey)}
													>
														清空
													</Button>
													<Button
														size="sm"
														disabled={bulkUpdating || selectedSet.size === 0}
														onclick={() => bulkSetEnabled(sourceKey, sourceConfig.type, true)}
													>
														批量启用
													</Button>
													<Button
														size="sm"
														variant="secondary"
														disabled={bulkUpdating || selectedSet.size === 0}
														onclick={() => bulkSetEnabled(sourceKey, sourceConfig.type, false)}
													>
														批量禁用
													</Button>
												</div>
											{/if}
										</div>

										<div class="space-y-3">
											{#each sources as source (source.id)}
												<div
													class="flex {isMobileQuery.current
														? 'flex-col gap-3'
														: 'flex-row items-center justify-between gap-3'} rounded-lg border p-3"
												>
													{#if bulkMode}
														<label
															class="flex items-center {isMobileQuery.current ? 'self-start' : ''}"
														>
															<input
																type="checkbox"
																checked={selectedSet.has(source.id)}
																disabled={bulkUpdating}
																onchange={() => toggleSelect(sourceKey, source.id)}
																class="h-4 w-4 rounded border-gray-300"
															/>
														</label>
													{/if}
													<div class="min-w-0 flex-1">
														<div
															class="flex {isMobileQuery.current
																? 'flex-col gap-2'
																: 'flex-row items-center gap-2'} mb-1"
														>
															<span class="truncate font-medium">{source.name}</span>
															<Badge
																variant={source.enabled ? 'default' : 'secondary'}
																class="w-fit text-xs"
															>
																{source.enabled ? '已启用' : '已禁用'}
															</Badge>
														</div>
														<div class="text-muted-foreground truncate text-sm" title={source.path}>
															{source.path || '未设置路径'}
														</div>
														<div
															class="text-muted-foreground mt-1 flex items-center gap-2 text-xs"
															title="该视频源当前已发现的最新一条视频发布时间。最近 7 天内为绿色，8 到 30 天为黄色，31 天及以上为红色，可用于判断这个源最近是否还有更新"
														>
															<span>最新视频时间：</span>
															<Badge
																variant="outline"
																class={getLatestVideoTimeBadgeClass(source.latest_row_at)}
															>
																{formatLatestVideoTime(source.latest_row_at)}
															</Badge>
														</div>
														<!-- 显示对应类型的ID -->
														<div class="text-muted-foreground mt-1 text-xs">
															{#if sourceConfig.type === 'favorite' && source.f_id}
																收藏夹ID: {source.f_id}
															{:else if sourceConfig.type === 'collection' && source.s_id}
																合集ID: {source.s_id}
																{#if source.m_id}
																	| UP主ID: {source.m_id}{/if}
															{:else if sourceConfig.type === 'submission' && source.upper_id}
																UP主ID: {source.upper_id}
																{#if source.selected_videos}
																	{@const selectedCount = (() => {
																		try {
																			return JSON.parse(source.selected_videos).length;
																		} catch {
																			return 0;
																		}
																	})()}
																	{#if selectedCount > 0}
																		<span class="ml-2 text-purple-600"
																			>| 已选 {selectedCount} 个历史投稿</span
																		>
																	{/if}
																{/if}
															{:else if sourceConfig.type === 'bangumi' || sourceConfig.type === 'pugv'}
																{#if source.season_id}<span class="block"
																		>{sourceConfig.type === 'pugv' ? '课程ID' : '主季度ID'}: {source.season_id}</span
																	>{/if}
																{#if source.selected_seasons?.length}
																	<span class="block"
																		>已选季度ID: {source.selected_seasons.join(', ')}</span
																	>
																{/if}
																{#if source.media_id}<span class="block"
																		>Media ID: {source.media_id}</span
																	>{/if}
															{:else if sourceConfig.type === 'manga'}
																{#if source.media_id}
																	<span class="block">漫画ID: {source.media_id}</span>
																{/if}
																<span class="block">按「作品目录 + 每话一个 CBZ」落盘</span>
															{:else if sourceConfig.type === 'watch_later'}
																稍后再看 (无特定ID)
															{:else if isExternalSourceType(sourceConfig.type)}
																<span class="block">来源：{source.source_type ?? 'YouTube'}</span>
																{#if source.url}<span class="block truncate" title={source.url}
																		>{source.url}</span
																	>{/if}
																<span class="block">
																	待下载 {source.pending_count ?? 0} · 已完成 {source.completed_count ??
																		0} · 失败 {source.failed_count ?? 0}
																</span>
															{/if}
														</div>
														{#if source.scan_deleted_videos}
															<div class="mt-1 text-xs text-blue-600">扫描删除视频已持续启用</div>
														{:else if source.scan_deleted_videos_once}
															<div class="mt-1 text-xs text-orange-600">本轮扫描删除视频已启用</div>
														{/if}
														{#if source.keyword_filters && source.keyword_filters.length > 0}
															<div class="mt-1 text-xs text-purple-600">
																已配置 {source.keyword_filters.length} 个关键词过滤器
															</div>
														{/if}
														<!-- 下载选项状态显示 -->
														<div class="mt-1 flex flex-wrap gap-2 text-xs">
															{#if source.audio_only}
																<span class="text-amber-600">仅音频模式</span>
																{#if source.audio_only_m4a_only}
																	<span class="text-amber-500">仅M4A</span>
																{/if}
															{/if}
															{#if source.flat_folder}
																<span class="text-purple-600">平铺目录</span>
															{/if}
															{#if (sourceConfig.type === 'douyin' || sourceConfig.type === 'tiktok') && source.generate_image_post_video === false}
																<span class="text-sky-600">图文不生成视频</span>
															{/if}
															{#if source.split_chapters_after_download}
																<span class="text-emerald-600">分章下载</span>
															{/if}
															{#if source.filter_option}
																<span class="text-cyan-600">自定义码率</span>
															{/if}
															{#if !isExternalSourceType(sourceConfig.type) && source.download_charge_videos === false}
																<span class="text-pink-600">充电视频下载已禁用</span>
															{/if}
															{#if source.use_dynamic_api}
																<span class="text-blue-600">动态API已启用</span>
															{/if}
															{#if source.download_danmaku === false}
																<span class="text-gray-500"
																	>{sourceConfig.type === 'youtube'
																		? '直播聊天下载已禁用'
																		: '弹幕下载已禁用'}</span
																>
															{/if}
															{#if source.download_subtitle === false}
																<span class="text-gray-500">字幕下载已禁用</span>
															{:else if !isExternalSourceType(sourceConfig.type) && source.download_ai_subtitle === false}
																<span class="text-gray-500">AI 字幕已禁用</span>
															{:else}
																<span class="text-blue-600">
																	{isExternalSourceType(sourceConfig.type) ? '字幕' : 'AI 字幕'}
																	{getAiSubtitleLanguageLabel(source.ai_subtitle_language)}
																</span>
															{/if}
															{#if source.ai_rename}
																<span class="text-blue-600">
																	AI重命名已启用{#if source.ai_rename_video_prompt || source.ai_rename_audio_prompt}（自定义提示词）{/if}
																</span>
															{/if}
														</div>
													</div>

													<div class="flex flex-wrap items-center justify-end gap-1 sm:ml-4">
														<!-- 启用/禁用 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleEnabled(
																	sourceConfig.type,
																	source.id,
																	source.enabled,
																	source.name
																)}
															title={source.enabled ? '禁用' : '启用'}
															class="h-8 w-8 p-0"
														>
															<PowerIcon
																class="h-4 w-4 {source.enabled
																	? 'text-green-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 选择历史投稿（仅投稿类型显示） -->
														{#if sourceConfig.type === 'submission'}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleSelectSubmissionVideos(
																		source.id,
																		source.upper_id,
																		source.name,
																		source.selected_videos
																	)}
																title="选择历史投稿"
																class="h-8 w-8 p-0"
															>
																<ListVideoIcon class="h-4 w-4 text-purple-600" />
															</Button>

															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleDynamicApi(
																		source.id,
																		source.use_dynamic_api ?? false
																	)}
																title="只有使用动态API才能拉取到动态视频，但该接口不提供分页参数，每次请求只能拉取12条视频。这会一定程度上增加请求次数，用户可根据实际情况酌情选择，推荐仅在UP主有较多动态视频时开启。"
																class="h-8 w-8 p-0"
															>
																<ActivityIcon
																	class="h-4 w-4 {source.use_dynamic_api
																		? 'text-blue-600'
																		: 'text-gray-400'}"
																/>
															</Button>
														{/if}

														{#if !isExternalSourceType(sourceConfig.type)}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleDownloadChargeVideos(
																		sourceConfig.type,
																		source.id,
																		source.download_charge_videos ?? true
																	)}
																title={source.download_charge_videos !== false
																	? '禁用充电视频下载'
																	: '启用充电视频下载'}
																class="h-8 w-8 p-0"
															>
																<BatteryChargingIcon
																	class="h-4 w-4 {source.download_charge_videos !== false
																		? 'text-pink-600'
																		: 'text-gray-400'}"
																/>
															</Button>

															{#if sourceConfig.type !== 'bangumi' && sourceConfig.type !== 'pugv' && sourceConfig.type !== 'manga'}
																<Button
																	size="sm"
																	variant="ghost"
																	onclick={() =>
																		handleRetryChargeVideos(sourceConfig.type, source.id)}
																	disabled={retryingChargeVideoSources.has(
																		`${sourceConfig.type}:${source.id}`
																	)}
																	title="重试充电视频"
																	class="h-8 w-8 p-0"
																>
																	<BatteryChargingIcon
																		class="h-4 w-4 {retryingChargeVideoSources.has(
																			`${sourceConfig.type}:${source.id}`
																		)
																			? 'text-gray-400'
																			: 'text-pink-600'}"
																	/>
																</Button>
															{/if}
														{/if}

														<!-- 重设路径 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleResetPath(
																	sourceConfig.type,
																	source.id,
																	source.name,
																	source.path
																)}
															title="重设路径"
															class="h-8 w-8 p-0"
														>
															<FolderOpenIcon class="h-4 w-4 text-orange-600" />
														</Button>

														<!-- 扫描删除视频设置 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleScanDeleted(
																	sourceConfig.type,
																	source.id,
																	source.scan_deleted_videos
																)}
															title={source.scan_deleted_videos
																? '关闭持续扫描已删除'
																: '持续启用扫描已删除'}
															class="h-8 w-8 p-0"
														>
															<RotateCcwIcon
																class="h-4 w-4 {source.scan_deleted_videos
																	? 'text-blue-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleScanDeletedOnce(
																	sourceConfig.type,
																	source.id,
																	source.scan_deleted_videos_once
																)}
															title={source.scan_deleted_videos_once
																? '取消本轮扫描已删除'
																: '本轮扫描已删除一次'}
															class="h-8 w-8 p-0"
														>
															<HistoryIcon
																class="h-4 w-4 {source.scan_deleted_videos_once
																	? 'text-orange-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 源级流过滤/码率设置 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleOpenFilterOptionDialog(sourceConfig.type, source)}
															title={source.filter_option
																? '编辑源级码率/流过滤'
																: '设置源级码率/流过滤'}
															class="h-8 w-8 p-0"
														>
															<SlidersHorizontalIcon
																class="h-4 w-4 {source.filter_option
																	? 'text-cyan-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 关键词过滤 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleOpenKeywordFilter(sourceConfig.type, source.id, source.name)}
															title="关键词过滤"
															class="h-8 w-8 p-0"
														>
															<FilterIcon
																class="h-4 w-4 {hasSourceKeywordFilters(source)
																	? 'text-purple-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 仅下载音频 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleAudioOnly(
																	sourceConfig.type,
																	source.id,
																	source.audio_only ?? false
																)}
															title={source.audio_only ? '禁用仅音频模式' : '启用仅音频模式'}
															class="h-8 w-8 p-0"
														>
															<MusicIcon
																class="h-4 w-4 {source.audio_only
																	? 'text-amber-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 仅保留M4A（仅在音频模式开启时显示） -->
														{#if source.audio_only}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleAudioOnlyM4aOnly(
																		sourceConfig.type,
																		source.id,
																		source.audio_only_m4a_only ?? false
																	)}
																title={source.audio_only_m4a_only
																	? '禁用仅M4A模式'
																	: '启用仅M4A模式'}
																class="h-8 w-8 p-0"
															>
																<FileAudioIcon
																	class="h-4 w-4 {source.audio_only_m4a_only
																		? 'text-amber-500'
																		: 'text-gray-400'}"
																/>
															</Button>
														{/if}

														<!-- 平铺目录 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleFlatFolder(
																	sourceConfig.type,
																	source.id,
																	source.flat_folder ?? false
																)}
															title={source.flat_folder ? '禁用平铺目录' : '启用平铺目录'}
															class="h-8 w-8 p-0"
														>
															<FolderSyncIcon
																class="h-4 w-4 {source.flat_folder
																	? 'text-purple-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 图文作品合成视频 -->
														{#if sourceConfig.type === 'douyin' || sourceConfig.type === 'tiktok'}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleGenerateImagePostVideo(
																		sourceConfig.type,
																		source.id,
																		source.generate_image_post_video ?? true
																	)}
																title={source.generate_image_post_video === false
																	? '启用图文作品合成视频'
																	: '关闭图文作品合成视频（仅保存原图和配乐）'}
																class="h-8 w-8 p-0"
															>
																<ImageIcon
																	class="h-4 w-4 {source.generate_image_post_video === false
																		? 'text-gray-400'
																		: 'text-sky-600'}"
																/>
															</Button>
														{/if}

														<!-- 分章下载 -->
														{#if !isExternalSourceType(sourceConfig.type)}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleSplitChaptersAfterDownload(
																		sourceConfig.type,
																		source.id,
																		source.split_chapters_after_download ?? false
																	)}
																title={source.split_chapters_after_download
																	? '禁用分章下载'
																	: '启用分章下载'}
																class="h-8 w-8 p-0"
															>
																<ListTreeIcon
																	class="h-4 w-4 {source.split_chapters_after_download
																		? 'text-emerald-600'
																		: 'text-gray-400'}"
																/>
															</Button>
														{/if}

														<!-- 下载弹幕 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleDownloadDanmaku(
																	sourceConfig.type,
																	source.id,
																	source.download_danmaku ?? true
																)}
															title={sourceConfig.type === 'youtube'
																? source.download_danmaku !== false
																	? '禁用直播聊天下载'
																	: '启用直播聊天下载'
																: source.download_danmaku !== false
																	? '禁用弹幕下载'
																	: '启用弹幕下载'}
															class="h-8 w-8 p-0"
														>
															<MessageSquareTextIcon
																class="h-4 w-4 {source.download_danmaku !== false
																	? 'text-green-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 下载字幕 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleToggleDownloadSubtitle(
																	sourceConfig.type,
																	source.id,
																	source.download_subtitle ?? true
																)}
															title={source.download_subtitle !== false
																? '禁用字幕下载'
																: '启用字幕下载'}
															class="h-8 w-8 p-0"
														>
															<SubtitlesIcon
																class="h-4 w-4 {source.download_subtitle !== false
																	? 'text-green-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- AI 字幕 -->
														{#if !isExternalSourceType(sourceConfig.type)}
															<Button
																size="sm"
																variant="ghost"
																onclick={() =>
																	handleToggleDownloadAiSubtitle(
																		sourceConfig.type,
																		source.id,
																		source.download_ai_subtitle ?? true
																	)}
																disabled={source.download_subtitle === false}
																title={source.download_ai_subtitle !== false
																	? '禁用 AI 字幕下载'
																	: '启用 AI 字幕下载'}
																class="h-8 w-8 p-0"
															>
																<LanguagesIcon
																	class="h-4 w-4 {source.download_subtitle !== false &&
																	source.download_ai_subtitle !== false
																		? 'text-blue-600'
																		: 'text-gray-400'}"
																/>
															</Button>
														{/if}

														<CustomSelect
															value={normalizeAiSubtitleLanguage(source.ai_subtitle_language)}
															options={AI_SUBTITLE_LANGUAGE_OPTIONS}
															disabled={source.download_subtitle === false ||
																(!isExternalSourceType(sourceConfig.type) &&
																	source.download_ai_subtitle === false)}
															title={isExternalSourceType(sourceConfig.type)
																? `${sourceConfig.type === 'douyin' ? '抖音' : 'YouTube'} 字幕优先语言，缺失时按来源语言回退`
																: 'AI 字幕优先语言，目标语言缺失时回退中文'}
															class="h-8 w-[76px] rounded-md border border-gray-200 bg-white px-1 text-xs text-gray-700 disabled:cursor-not-allowed disabled:opacity-50 dark:border-gray-700 dark:bg-gray-800 dark:text-gray-200"
															size="sm"
															onChange={(nextValue) =>
																handleUpdateAiSubtitleLanguage(
																	sourceConfig.type,
																	source.id,
																	String(nextValue ?? DEFAULT_AI_SUBTITLE_LANGUAGE)
																)}
														/>

														<!-- AI重命名 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleOpenAiPromptDialog(
																	sourceConfig.type,
																	source.id,
																	source.name,
																	source.ai_rename ?? false,
																	source.ai_rename_video_prompt ?? '',
																	source.ai_rename_audio_prompt ?? '',
																	source.ai_rename_enable_multi_page ?? false,
																	source.ai_rename_enable_collection ?? false,
																	source.ai_rename_enable_bangumi ?? false,
																	source.ai_rename_rename_parent_dir ?? false
																)}
															title="AI重命名设置"
															class="h-8 w-8 p-0"
														>
															<SparklesIcon
																class="h-4 w-4 {source.ai_rename
																	? 'text-blue-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- AI批量重命名历史 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleAiRenameHistory(
																	sourceConfig.type,
																	source.id,
																	source.name,
																	source.ai_rename_video_prompt ?? '',
																	source.ai_rename_audio_prompt ?? '',
																	source.ai_rename_enable_multi_page ?? false,
																	source.ai_rename_enable_collection ?? false,
																	source.ai_rename_enable_bangumi ?? false,
																	source.ai_rename_rename_parent_dir ?? false
																)}
															title="AI批量重命名历史文件"
															class="h-8 w-8 p-0"
														>
															<HistoryIcon
																class="h-4 w-4 {source.ai_rename
																	? 'text-cyan-600'
																	: 'text-gray-400'}"
															/>
														</Button>

														<!-- 删除 -->
														<Button
															size="sm"
															variant="ghost"
															onclick={() =>
																handleDeleteSource(sourceConfig.type, source.id, source.name)}
															title="删除"
															class="h-8 w-8 p-0"
														>
															<TrashIcon class="text-destructive h-4 w-4" />
														</Button>
													</div>
												</div>
											{/each}
										</div>
									{:else}
										<EmptyState
											icon={sourceConfig.icon}
											title={`暂无${sourceConfig.title}`}
											description={sourceConfig.type === 'favorite'
												? '还没有添加任何收藏夹订阅'
												: sourceConfig.type === 'collection'
													? '还没有添加任何合集或列表订阅'
													: sourceConfig.type === 'submission'
														? '还没有添加任何UP主投稿订阅'
														: '还没有添加稍后再看订阅'}
											class="py-8"
										>
											{#snippet actions()}
												<Button
													size="sm"
													variant="outline"
													onclick={() =>
														navigateToAddSource(
															isExternalSourceType(sourceConfig.type)
																? sourceConfig.type
																: 'bilibili'
														)}
												>
													<PlusIcon class="mr-2 h-4 w-4" />
													添加{sourceConfig.title}
												</Button>
											{/snippet}
										</EmptyState>
									{/if}
								</CardContent>
							{/if}
						</Card>
					{/each}
				</div>
			{/if}
		</div>
	</Tabs.Root>
</div>

<!-- B站源扫描优化弹窗 -->
<AlertDialog.Root bind:open={showSubmissionScanConfigDialog}>
	<AlertDialog.Content class="max-w-2xl">
		<AlertDialog.Header>
			<AlertDialog.Title title="配置合集、收藏夹和UP主投稿源的扫描优化策略">
				B站源扫描优化
			</AlertDialog.Title>
			<AlertDialog.Description>
				分批扫描覆盖合集、收藏夹和UP主投稿源；自适应会对长期无更新的源自动降频，减少风控概率。
			</AlertDialog.Description>
		</AlertDialog.Header>

		<div class="mt-3 grid gap-4 md:grid-cols-3">
			<div class="space-y-1">
				<Label>每轮扫描数量</Label>
				<Input
					type="number"
					min="0"
					step="1"
					disabled={submissionScanConfigLoading || submissionScanConfigSaving}
					bind:value={submissionScanBatchSize}
				/>
				<div class="text-muted-foreground text-xs">
					0 表示不限制；统计合集、收藏夹和投稿源总数。源多时建议从 20~40 开始。
				</div>
			</div>

			<div class="flex items-center gap-3 md:pt-7">
				<Switch
					disabled={submissionScanConfigLoading || submissionScanConfigSaving}
					bind:checked={submissionAdaptiveScan}
				/>
				<div class="space-y-0.5">
					<Label>自适应扫描频率</Label>
					<div class="text-muted-foreground text-xs">
						合集、收藏夹和投稿源连续无更新时都会逐步延长扫描间隔。
					</div>
				</div>
			</div>

			<div class="space-y-1">
				<Label>最大间隔（小时）</Label>
				<Input
					type="number"
					min="1"
					max="168"
					step="1"
					disabled={!submissionAdaptiveScan ||
						submissionScanConfigLoading ||
						submissionScanConfigSaving}
					bind:value={submissionAdaptiveMaxHours}
				/>
				<div class="text-muted-foreground text-xs">范围 1~168。</div>
			</div>
		</div>

		<AlertDialog.Footer class="mt-4">
			<Button
				size="sm"
				variant="outline"
				disabled={submissionScanConfigLoading || submissionScanConfigSaving}
				onclick={loadSubmissionScanConfig}
			>
				刷新
			</Button>
			<Button
				size="sm"
				variant="outline"
				disabled={submissionScanConfigSaving}
				onclick={() => (showSubmissionScanConfigDialog = false)}
			>
				关闭
			</Button>
			<Button
				size="sm"
				disabled={submissionScanConfigLoading || submissionScanConfigSaving}
				onclick={saveSubmissionScanConfig}
			>
				{submissionScanConfigSaving ? '保存中…' : '保存'}
			</Button>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<!-- 源级流过滤/码率设置对话框 -->
<AlertDialog.Root bind:open={showFilterOptionDialog}>
	<AlertDialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-3xl">
		<AlertDialog.Header>
			<AlertDialog.Title title="单独设置该同步源使用的视频/音频质量筛选规则">
				源级码率设置
			</AlertDialog.Title>
			<AlertDialog.Description>
				为「{filterOptionInfo.name}」单独设置视频质量、音频质量和编码优先级；继承全局时会使用设置页的全局视频质量配置。
			</AlertDialog.Description>
		</AlertDialog.Header>

		<div class="mt-4 space-y-5">
			<div class="flex items-center justify-between rounded-lg border p-3">
				<div class="space-y-1">
					<Label for="filter-option-inherit-global">继承全局流过滤设置</Label>
					<p class="text-muted-foreground text-xs">
						开启后清空该源的自定义配置；关闭后保存当前编辑器内容作为该源专用码率规则。
					</p>
				</div>
				<Switch
					id="filter-option-inherit-global"
					disabled={filterOptionSaving}
					bind:checked={filterOptionInheritGlobal}
				/>
			</div>

			{#if filterOptionInheritGlobal}
				<div class="text-muted-foreground rounded-lg border border-dashed p-4 text-sm">
					当前将继承全局配置。如需给该专集、UP、收藏夹或稍后再看任务单独限码率，请关闭上面的开关。
				</div>
			{:else}
				<FilterOptionEditor
					value={filterOptionDraft}
					disabled={filterOptionSaving}
					on:change={(event) => (filterOptionDraft = event.detail)}
				/>
			{/if}
		</div>

		<AlertDialog.Footer class="mt-4">
			<Button
				size="sm"
				variant="outline"
				disabled={filterOptionSaving}
				onclick={() => (showFilterOptionDialog = false)}
			>
				取消
			</Button>
			<Button size="sm" disabled={filterOptionSaving} onclick={handleSaveFilterOption}>
				{filterOptionSaving ? '保存中…' : '保存'}
			</Button>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<!-- 删除确认对话框 -->
<DeleteVideoSourceDialog
	bind:isOpen={showDeleteDialog}
	sourceName={deleteSourceInfo.name}
	sourceType={deleteSourceInfo.type}
	on:confirm={handleConfirmDelete}
	on:cancel={handleCancelDelete}
/>

<!-- 路径重设对话框 -->
<ResetPathDialog
	bind:isOpen={showResetPathDialog}
	sourceName={resetPathSourceInfo.name}
	sourceType={resetPathSourceInfo.type}
	currentPath={resetPathSourceInfo.currentPath}
	on:confirm={handleConfirmResetPath}
	on:cancel={handleCancelResetPath}
/>

<!-- 投稿选择对话框 -->
<SubmissionSelectionDialog
	bind:isOpen={showSubmissionSelectionDialog}
	sourceId={submissionSelectionInfo.id}
	upperId={submissionSelectionInfo.upperId}
	upperName={submissionSelectionInfo.upperName}
	initialSelectedVideos={submissionSelectionInfo.selectedVideos}
	on:confirm={handleConfirmSubmissionSelection}
	on:cancel={handleCancelSubmissionSelection}
/>

<!-- 关键词过滤对话框 -->
<KeywordFilterDialog
	bind:isOpen={showKeywordFilterDialog}
	sourceName={keywordFilterInfo.name}
	sourceType={keywordFilterInfo.type}
	sourceId={keywordFilterInfo.id}
	on:save={handleKeywordFilterSave}
	on:cancel={handleKeywordFilterCancel}
/>

<!-- AI提示词设置对话框 -->
<AiPromptDialog
	bind:isOpen={showAiPromptDialog}
	sourceName={aiPromptInfo.name}
	sourceType={aiPromptInfo.type}
	sourceId={aiPromptInfo.id}
	initialVideoPrompt={aiPromptInfo.videoPrompt}
	initialAudioPrompt={aiPromptInfo.audioPrompt}
	initialAiRename={aiPromptInfo.aiRename}
	initialEnableMultiPage={aiPromptInfo.enableMultiPage}
	initialEnableCollection={aiPromptInfo.enableCollection}
	initialEnableBangumi={aiPromptInfo.enableBangumi}
	initialRenameParentDir={aiPromptInfo.renameParentDir}
	on:save={handleAiPromptSave}
/>

<!-- AI批量重命名历史对话框 -->
<AiRenameHistoryDialog
	bind:isOpen={showAiRenameHistoryDialog}
	sourceName={aiRenameHistoryInfo.name}
	sourceType={aiRenameHistoryInfo.type}
	sourceId={aiRenameHistoryInfo.id}
	initialVideoPrompt={aiRenameHistoryInfo.videoPrompt}
	initialAudioPrompt={aiRenameHistoryInfo.audioPrompt}
	initialEnableMultiPage={aiRenameHistoryInfo.enableMultiPage}
	initialEnableCollection={aiRenameHistoryInfo.enableCollection}
	initialEnableBangumi={aiRenameHistoryInfo.enableBangumi}
	initialRenameParentDir={aiRenameHistoryInfo.renameParentDir}
	on:complete={handleAiRenameHistoryComplete}
/>
