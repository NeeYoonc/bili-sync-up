import type { ConfigResponse, VideoCategory } from './types';

/** 支持快捷路径模板的平台（与后端 source_type 的平台前缀一致） */
export type QuickSubscribePlatform = 'bilibili' | 'youtube' | 'douyin' | 'tiktok';

export interface QuickSubscribePathType {
	/** 与后端 source_type 实际取值一致（添加源页 YouTubeSourceType / 源类型下拉的 value） */
	type: string;
	label: string;
	/** 回退到「平台通用模板」时使用的旧模板类别 */
	category: VideoCategory;
}

export interface QuickSubscribePlatformTemplates {
	platform: QuickSubscribePlatform;
	label: string;
	types: QuickSubscribePathType[];
}

/**
 * 平台 × 订阅类型的模板清单。
 *
 * key 规则：`${platform}:${type}`，type 直接使用后端 source_type，取值已在
 * add-source 页的 YouTubeSourceType / B 站 VideoCategory 与后端 SourceType 之间核对过：
 * - bilibili：favorite / collection / submission / bangumi / pugv / manga（VideoCategory 原值）
 * - youtube：channel / playlist / subscriptions / liked / watch_later
 * - douyin：douyin（作者主页）/ douyin_liked / douyin_collection / douyin_watch_later /
 *   douyin_theater / douyin_series / douyin_mix
 * - tiktok：tiktok_favorite / tiktok_collection（作者主页 `tiktok` 归到 submission 类别，不单列模板）
 */
export const PLATFORM_PATH_TEMPLATES: QuickSubscribePlatformTemplates[] = [
	{
		platform: 'bilibili',
		label: 'B站',
		types: [
			{ type: 'favorite', label: '收藏夹', category: 'favorite' },
			{ type: 'collection', label: '合集', category: 'collection' },
			{ type: 'submission', label: 'UP主投稿', category: 'submission' },
			{ type: 'bangumi', label: '番剧', category: 'bangumi' },
			{ type: 'pugv', label: '课程', category: 'pugv' },
			{ type: 'manga', label: '漫画', category: 'manga' }
		]
	},
	{
		platform: 'youtube',
		label: 'YouTube',
		types: [
			{ type: 'channel', label: '频道', category: 'submission' },
			{ type: 'playlist', label: '播放列表', category: 'collection' },
			{ type: 'subscriptions', label: '我的订阅', category: 'submission' },
			{ type: 'liked', label: '喜欢的视频', category: 'favorite' },
			{ type: 'watch_later', label: '稍后再看', category: 'favorite' }
		]
	},
	{
		platform: 'douyin',
		label: '抖音',
		types: [
			{ type: 'douyin', label: '作者主页', category: 'submission' },
			{ type: 'douyin_liked', label: '我的喜欢', category: 'favorite' },
			{ type: 'douyin_collection', label: '收藏夹', category: 'collection' },
			{ type: 'douyin_watch_later', label: '稍后再看', category: 'favorite' },
			{ type: 'douyin_theater', label: '剧场', category: 'collection' },
			{ type: 'douyin_series', label: '短剧', category: 'collection' },
			{ type: 'douyin_mix', label: '合集', category: 'collection' }
		]
	},
	{
		platform: 'tiktok',
		label: 'TikTok',
		types: [
			{ type: 'tiktok_favorite', label: '收藏', category: 'favorite' },
			{ type: 'tiktok_collection', label: '合集', category: 'collection' }
		]
	}
];

/** 一次「添加源」所对应的平台、订阅类型与旧模板类别 */
export interface QuickSubscribeTarget {
	platform: QuickSubscribePlatform;
	sourceType: string;
	category: VideoCategory;
}

/** 旧版 6 个字段（仅 B 站使用），键是 VideoCategory */
export type LegacyQuickSubscribePaths = Partial<Record<VideoCategory, string | undefined>>;

/** resolveQuickSubscribePath 只依赖这一个可选字段，方便添加源页用局部状态构造 */
export interface QuickSubscribePathConfig {
	quick_subscribe_paths?: Record<string, string>;
}

export const DEFAULT_QUICK_SUBSCRIBE_TEMPLATE = '{{name}}';

export function quickSubscribePathKey(
	platform: QuickSubscribePlatform,
	sourceType: string
): string {
	return `${platform}:${sourceType}`;
}

/** 订阅类型 → 旧模板类别（找不到时按平台兜底） */
export function quickSubscribeCategory(
	platform: QuickSubscribePlatform,
	sourceType: string
): VideoCategory {
	for (const group of PLATFORM_PATH_TEMPLATES) {
		if (group.platform !== platform) continue;
		const matched = group.types.find((entry) => entry.type === sourceType);
		if (matched) return matched.category;
	}
	if (platform === 'bilibili') {
		const legacyCategories: VideoCategory[] = [
			'favorite',
			'collection',
			'submission',
			'bangumi',
			'pugv',
			'manga'
		];
		return (legacyCategories as string[]).includes(sourceType)
			? (sourceType as VideoCategory)
			: 'submission';
	}
	return 'submission';
}

export function legacyQuickSubscribePathsFromConfig(
	config: ConfigResponse
): LegacyQuickSubscribePaths {
	return {
		favorite: config.favorite_quick_subscribe_path,
		collection: config.collection_quick_subscribe_path,
		submission: config.submission_quick_subscribe_path,
		bangumi: config.bangumi_quick_subscribe_path,
		pugv: config.pugv_quick_subscribe_path,
		manga: config.manga_quick_subscribe_path
	};
}

/**
 * 解析某个源的快捷路径模板。
 *
 * 优先级：`platform:sourceType` → 平台通用 `platform:<category>` → 旧 6 字段（仅 B 站）→ `{{name}}`。
 * 后端字段缺失（旧版本）时按空 map 处理，B 站仍能回退旧字段，行为与升级前一致。
 */
export function resolveQuickSubscribePath(
	config: QuickSubscribePathConfig,
	platform: QuickSubscribePlatform,
	sourceType: string,
	legacy?: LegacyQuickSubscribePaths
): string {
	const pathMap = config.quick_subscribe_paths ?? {};
	const exact = pathMap[quickSubscribePathKey(platform, sourceType)]?.trim();
	if (exact) return exact;

	const category = quickSubscribeCategory(platform, sourceType);
	const platformDefault = pathMap[quickSubscribePathKey(platform, category)]?.trim();
	if (platformDefault) return platformDefault;

	if (platform === 'bilibili') {
		const legacyTemplate = legacy?.[category]?.trim();
		if (legacyTemplate) return legacyTemplate;
	}

	return DEFAULT_QUICK_SUBSCRIBE_TEMPLATE;
}
