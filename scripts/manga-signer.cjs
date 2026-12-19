#!/usr/bin/env node
/**
 * 哔哩哔哩漫画（manga.bilibili.com）请求签名 / 加解密 sidecar。
 *
 * 2026-12 站点改版后的协议（节点 2026-12-19 重写）：
 *   - 页面 detail → bili.*.js（webpack 运行时 + spNK 模块 + wasm 文件名）
 *     → detail.*.js（M2 SDK 脚本哈希、x-bili-data-sn 常量）→ s1.hdslb.com 静态资源
 *   - 请求体 {"<字段>": <值>, "m2": "<由站点 SDK + wasm 生成的密文>"}
 *   - URL 参数 device=pc&platform=web&ultra_sign=<签名>&nov=27&a=810
 *   - 必需请求头 x-bili-data-sn（站点构建产物中的硬编码常量）
 *   - 响应体 {"code":0,"data":null,"bytesData":"<密文>"}，用站点 wasm 解密
 *   - ImageToken 额外需要 m1（客户端 ECDH P-256 公钥 raw 点的 base64）
 *   - 加密原图的直链走 `mangaup.hdslb.com` + `cpx`，响应是逐次改写的 DRM 载荷（首字节 0x08），
 *     用站点 wasm 的图片解密函数还原（私钥必须与 ImageToken 的 m1 同源）
 *
 * 新版 M2 SDK 是浏览器脚本（CryptoJS + FingerprintJS + client/CdnCryptoSDK + spNK 模块），
 * 这里用 Node `vm` 加一层浏览器 DOM 桩直接跑它们，wasm 核心（F4EO）用 Node 的 WebAssembly 自实现，
 * 不依赖浏览器、也不下载任何 npm 包。
 *
 * 用法（一次性）：
 *   node manga-signer.cjs bootstrap [--force]
 *   node manga-signer.cjs comic-detail '{"comic_id":25969}'
 *   node manga-signer.cjs image-index  '{"ep_id":934687}'
 *   node manga-signer.cjs image-token  '{"ep_id":934687}'
 *   node manga-signer.cjs chapter-pages '{"ep_id":934687}'
 *   node manga-signer.cjs download     '{"url":"https://...","out":"C:/tmp/1.jpg"}'
 *   node manga-signer.cjs search       '{"keyword":"碧蓝之海"}'
 *   node manga-signer.cjs fetch-image  '{"url":"https://mangaup...","key":"<chapter-pages 的 key>","out":"C:/tmp/p004.jpg"}'
 *
 * 用法（常驻，NDJSON over stdin/stdout，供 Rust 复用同一个运行时）：
 *   node manga-signer.cjs serve
 *   > {"id":1,"cmd":"chapter-pages","args":{"ep_id":934687}}
 *   < {"id":1,"ok":true,"result":{...}}
 *   > {"cmd":"shutdown"}
 *
 * 环境变量：
 *   MANGA_COOKIE  B站 Cookie（SESSDATA / bili_jct / buvid3 / buvid4 / DedeUserID）
 *   MANGA_BUVID3  buvid3 值（解密响应时兜底）
 *   MANGA_CACHE   缓存目录，默认 ~/.bili-sync/manga
 *   MANGA_SN      跳过 sn 探测，直接使用给定常量
 *   MANGA_PROXY   HTTP 代理（http://host:port），可选
 */

"use strict";

const fs = require("fs");
const os = require("os");
const path = require("path");
const http = require("http");
const https = require("https");
const tls = require("tls");
const crypto = require("crypto");
const vm = require("vm");
const readline = require("readline");

const MANGA_ORIGIN = "https://manga.bilibili.com";
const DETAIL_URL = MANGA_ORIGIN + "/detail/mc25969";
const CANONICAL_QUERY = "device=pc&platform=web&nov=27&eot=812";
const URL_SUFFIX = "?device=pc&platform=web&ultra_sign={sign}&nov=27&a=810";
const UA =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const CACHE_DIR = process.env.MANGA_CACHE || path.join(os.homedir(), ".bili-sync", "manga");
/** 站点构建常量：2026-12 版与旧版相同，作为 candidate 兜底 */
const KNOWN_SN = "1E74C20E5720FBF3BB351965D7A9DFC1";
/** CryptoJS 脚本在 2025-04 起一直放在这个固定地址，detail.js 里挤不出时兜底 */
const KNOWN_CRYPTO_URL =
  "https://activity.hdslb.com/blackboard/static/20250424/79521623691a9889a71defd0f4d0a43b/XdNhUHQNH1.js";
/** 缓存 schema 版本；改了资源结构/提取方式就加一，旧缓存会自动重建 */
const META_VERSION = 2;
const REFRESH_FAIL_TTL_MS = 10 * 60 * 1000;

function log(...args) {
  if (process.env.MANGA_QUIET) return;
  console.error("[manga]", ...args);
}

function ensureDir(dir) {
  fs.mkdirSync(dir, { recursive: true });
}

function shortUrl(url) {
  const text = String(url || "");
  const cut = text.indexOf("?");
  return cut >= 0 ? text.slice(0, cut) + "?…" : text;
}

function safeName(name, fallback) {
  const base = String(name || "")
    .split(/[\\/]/)
    .pop()
    .replace(/[^A-Za-z0-9._-]/g, "_");
  return base && base !== "." && base !== ".." ? base : fallback;
}

// ---------------------------------------------------------------- HTTP

let PROXY_AGENT = null;
let PROXY_READY = false;

function proxyAgent() {
  if (PROXY_READY) return PROXY_AGENT;
  PROXY_READY = true;
  const raw = process.env.MANGA_PROXY;
  if (!raw) return (PROXY_AGENT = null);
  let proxy;
  try {
    proxy = new URL(raw);
  } catch (e) {
    log("MANGA_PROXY 解析失败，忽略：" + raw);
    return (PROXY_AGENT = null);
  }
  const agent = new https.Agent({ keepAlive: false });
  agent.createConnection = (opts, cb) => {
    const headers = {};
    if (proxy.username) {
      headers["Proxy-Authorization"] =
        "Basic " + Buffer.from(proxy.username + ":" + proxy.password).toString("base64");
    }
    const creq = http.request({
      host: proxy.hostname,
      port: proxy.port || 80,
      method: "CONNECT",
      path: opts.host + ":" + (opts.port || 443),
      headers: headers,
    });
    creq.on("connect", (res, socket) => {
      if (res.statusCode !== 200) {
        socket.destroy();
        cb(new Error("代理 CONNECT 失败 " + res.statusCode));
        return;
      }
      const tlsSocket = tls.connect({ socket: socket, servername: opts.host });
      tlsSocket.once("secureConnect", () => cb(null, tlsSocket));
      tlsSocket.once("error", (e) => cb(e));
    });
    creq.on("error", (e) => cb(e));
    creq.end();
  };
  log("使用代理 " + raw);
  return (PROXY_AGENT = agent);
}

function request(url, options, body) {
  options = options || {};
  return new Promise((resolve, reject) => {
    const opts = {
      method: options.method || "GET",
      headers: Object.assign({ "User-Agent": UA }, options.headers || {}),
    };
    const agent = proxyAgent();
    if (agent) opts.agent = agent;
    const req = https.request(url, opts, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, buf: Buffer.concat(chunks) }));
    });
    req.on("error", reject);
    if (body) req.write(body);
    req.end();
  });
}

async function fetchText(url) {
  const res = await request(url);
  if (res.status !== 200) throw new Error("拉取失败 HTTP " + res.status + "：" + shortUrl(url));
  return res.buf.toString("utf8");
}

async function fetchBinary(url) {
  const res = await request(url);
  if (res.status !== 200) throw new Error("下载失败 HTTP " + res.status + "：" + shortUrl(url));
  return res.buf;
}

// ---------------------------------------------------------------- Cookie

function cookieHeader() {
  return process.env.MANGA_COOKIE || "";
}

function parseCookies(cookie) {
  const out = {};
  for (const part of String(cookie || "").split(";")) {
    const item = part.trim();
    if (!item) continue;
    const eq = item.indexOf("=");
    if (eq <= 0) continue;
    const key = item.slice(0, eq);
    let value = item.slice(eq + 1);
    try {
      value = decodeURIComponent(value);
    } catch (e) {
      /* 保留原值 */
    }
    out[key] = value;
  }
  return out;
}

function buvid3() {
  const mc = parseCookies(cookieHeader());
  return mc.buvid3 || process.env.MANGA_BUVID3 || "";
}

// ---------------------------------------------------------------- 资源提取

/** 从 detail 页面 HTML 里找 bili.*.js / detail.*.js 的完整 URL */
function parseScriptAssets(html) {
  const urls = [];
  const re = /(?:https?:)?\/\/[^"'\s<>\\]+?\/static\/js\/(?:bili|detail)\.[A-Za-z0-9_-]+\.js/g;
  const seen = new Set();
  for (const m of html.match(re) || []) {
    const url = m.startsWith("//") ? "https:" + m : m;
    if (!seen.has(url)) {
      seen.add(url);
      urls.push(url);
    }
  }
  const baseName = (url) => url.slice(url.lastIndexOf("/") + 1);
  return {
    biliUrl: urls.find((u) => baseName(u).startsWith("bili.")) || "",
    detailUrl: urls.find((u) => baseName(u).startsWith("detail.")) || "",
  };
}

/**
 * 从 webpack bundle 里切出一个模块的箭头函数体（bili.*.js 里所有模块都在一个对象字面量里）。
 *
 * 不能只按引号切分：模块里会出现带引号的正则字面量（如 /['"]/），会被误当成字符串开头；
 * 这里用一个小型词法扫描器同时识别单/双/模板字符串、注释与正则字面量。
 */
function extractModuleBody(source, moduleName) {
  const head = new RegExp(moduleName + "\\s*:\\s*\\([^)]*\\)\\s*=>\\s*\\{");
  const m = head.exec(source);
  if (!m) return null;
  const start = m.index + m[0].length;
  let i = start;
  let depth = 1;
  let mode = "code";
  while (i < source.length) {
    const ch = source[i];
    const nx = source[i + 1];
    if (mode === "code") {
      if (ch === "/" && nx === "/") {
        mode = "line";
        i += 2;
        continue;
      }
      if (ch === "/" && nx === "*") {
        mode = "block";
        i += 2;
        continue;
      }
      if (ch === '"' || ch === "'" || ch === "`") {
        mode = ch;
        i++;
        continue;
      }
      if (ch === "/" && regexAllowed(source, i)) {
        mode = "regex";
        i++;
        continue;
      }
      if (ch === "{") depth++;
      else if (ch === "}") {
        depth--;
        if (depth === 0) return source.slice(start, i);
      }
      i++;
    } else if (mode === "line") {
      if (ch === "\n") mode = "code";
      i++;
    } else if (mode === "block") {
      if (ch === "*" && nx === "/") {
        mode = "code";
        i += 2;
      } else {
        i++;
      }
    } else if (mode === "regex") {
      if (ch === "\\") {
        i += 2;
        continue;
      }
      if (ch === "[") {
        i++;
        while (i < source.length && source[i] !== "]") {
          if (source[i] === "\\") i++;
          i++;
        }
        i++;
        continue;
      }
      if (ch === "/") mode = "code";
      i++;
    } else {
      // 字符串 / 模板字符串
      if (ch === "\\") {
        i += 2;
        continue;
      }
      if (ch === mode) mode = "code";
      i++;
    }
  }
  return null;
}

/** 依据前一个有效 token 判断 `/` 是正则开头还是除号 */
function regexAllowed(source, index) {
  let j = index - 1;
  while (j >= 0 && /\s/.test(source[j])) j--;
  if (j < 0) return true;
  const ch = source[j];
  if ("([{,;:=!&|?+-*%^~<>".includes(ch)) return true;
  if (/[A-Za-z0-9_$]/.test(ch)) {
    let k = j;
    while (k >= 0 && /[A-Za-z0-9_$]/.test(source[k])) k--;
    const word = source.slice(k + 1, j + 1);
    return [
      "return",
      "typeof",
      "instanceof",
      "in",
      "of",
      "new",
      "delete",
      "void",
      "throw",
      "case",
      "do",
      "else",
      "yield",
      "await",
    ].includes(word);
  }
  return false;
}

function normalizeBase(raw) {
  let base = String(raw || "").trim();
  if (base.startsWith("//")) base = "https:" + base;
  if (!base.endsWith("/")) base += "/";
  return base;
}

/** 从 bili.*.js / detail.*.js 提取新版签名所需的全部资源坐标 */
function extractAssets(biliJs, detailJs) {
  let wasmName = "";
  const chunk = biliJs.match(/nPab\s*:\s*\([^)]*\)\s*=>\s*\{[^}]*\}/);
  if (chunk) {
    const m = chunk[0].match(/"([^"]+\.wasm)"/);
    if (m) wasmName = m[1];
  }
  if (!wasmName) {
    const m = biliJs.match(/\.exports\s*=\s*n\.p\s*\+\s*"([^"]+\.wasm)"/);
    if (m) wasmName = m[1];
  }
  if (!wasmName) throw new Error("未从 bili.js 提取到 wasm 文件名（站点可能已改版）");

  let base = "";
  const baseMatch = biliJs.match(/["'](\/\/[^"']*manga-pc\/)static\/js\//);
  if (baseMatch) base = baseMatch[1];
  if (!base) {
    const m = detailJs.match(/\/\/[A-Za-z0-9.-]+\/bfs\/manga-static\/manga-pc\//);
    if (m) base = m[0];
  }
  if (!base) throw new Error("未从站点脚本提取到静态资源 publicPath（站点可能已改版）");
  base = normalizeBase(base);

  const fpMatches = [...new Set(detailJs.match(/fingerprint\.[0-9a-f]{6,}\.js/g) || [])];
  const clMatches = [...new Set(detailJs.match(/client\.[0-9a-f]{6,}\.js/g) || [])];
  const fingerprintName = fpMatches[0] || "";
  const clientName = clMatches[0] || "";
  if (!fingerprintName || !clientName) {
    throw new Error("未从 detail.js 提取到 M2 SDK 脚本文件名（fingerprint/client，站点可能已改版）");
  }

  let cryptoUrl = "";
  const jsUrls = detailJs.match(/https?:\/\/[^"'\\\s]+?\.js/g) || [];
  cryptoUrl =
    jsUrls.find((u) => /activity\.hdslb\.com|blackboard\/static/.test(u)) ||
    (jsUrls.includes(KNOWN_CRYPTO_URL) ? KNOWN_CRYPTO_URL : "") ||
    KNOWN_CRYPTO_URL;

  const spNKBody = extractModuleBody(biliJs, "spNK");
  if (!spNKBody || spNKBody.length < 1000) {
    throw new Error("未从 bili.js 提取到 spNK 模块（站点可能已改版）");
  }

  const snSet = new Set();
  const envSn = (process.env.MANGA_SN || "").trim();
  if (envSn) snSet.add(envSn);
  for (const m of detailJs.match(/\b[0-9A-F]{32}\b/g) || []) snSet.add(m);
  snSet.add(KNOWN_SN);
  const snCandidates = [...snSet];

  let cryptoFile = "";
  if (cryptoUrl) {
    try {
      cryptoFile = safeName(new URL(cryptoUrl).pathname, "crypto.js");
    } catch (e) {
      cryptoFile = "crypto.js";
    }
  }

  return {
    base,
    wasmName,
    fingerprintName,
    clientName,
    cryptoUrl,
    cryptoFile,
    spNKBody,
    snCandidates,
  };
}

// ---------------------------------------------------------------- 浏览器桩 / SDK 运行时

function createContext(wasmBytes) {
  const ctx = {};
  Object.assign(ctx, {
    console,
    setTimeout,
    clearTimeout,
    setInterval,
    clearInterval,
    performance,
    crypto: globalThis.crypto,
    TextEncoder,
    TextDecoder,
    URL,
    URLSearchParams,
    atob,
    btoa,
    Uint8Array,
    Uint8ClampedArray,
    Uint16Array,
    Uint32Array,
    Int8Array,
    Int16Array,
    Int32Array,
    Float32Array,
    Float64Array,
    BigInt64Array,
    BigUint64Array,
    ArrayBuffer,
    DataView,
    WebAssembly,
    Error,
    TypeError,
    RangeError,
    SyntaxError,
    DOMException,
    Math,
    Date,
    JSON,
    Object,
    Array,
    Promise,
    Reflect,
    Proxy,
    Symbol,
    Map,
    Set,
    WeakMap,
    WeakSet,
    RegExp,
    String,
    Number,
    Boolean,
    BigInt,
    Function,
    isNaN,
    isFinite,
    parseInt,
    parseFloat,
    encodeURIComponent,
    decodeURIComponent,
    encodeURI,
    decodeURI,
    escape,
    unescape,
  });
  ctx.globalThis = ctx;
  ctx.window = ctx;
  ctx.self = ctx;
  ctx.top = ctx;
  ctx.parent = ctx;
  ctx.wasmBytes = wasmBytes;
  ctx.navigator = {
    userAgent: UA,
    appName: "Netscape",
    appVersion: "5.0 (Windows NT 10.0; Win64; x64)",
    appCodeName: "Mozilla",
    product: "Gecko",
    productSub: "20030107",
    vendor: "Google Inc.",
    vendorSub: "",
    platform: "Win32",
    language: "zh-CN",
    languages: ["zh-CN", "zh", "en"],
    hardwareConcurrency: 8,
    deviceMemory: 8,
    maxTouchPoints: 0,
    doNotTrack: null,
    cookieEnabled: true,
    onLine: true,
    webdriver: false,
    plugins: {
      length: 3,
      0: { name: "Chrome PDF Viewer" },
      1: { name: "Chromium PDF Viewer" },
      2: { name: "Microsoft Edge PDF Viewer" },
    },
    mimeTypes: { length: 2 },
  };
  ctx.screen = {
    width: 1920,
    height: 1080,
    availWidth: 1920,
    availHeight: 1040,
    colorDepth: 24,
    pixelDepth: 24,
    orientation: { type: "landscape-primary", angle: 0 },
  };
  ctx.innerWidth = 1512;
  ctx.innerHeight = 945;
  ctx.outerWidth = 1920;
  ctx.outerHeight = 1040;
  ctx.devicePixelRatio = 1;
  ctx.location = {
    href: "https://manga.bilibili.com/",
    origin: "https://manga.bilibili.com",
    protocol: "https:",
    host: "manga.bilibili.com",
    hostname: "manga.bilibili.com",
    pathname: "/",
    search: "",
    hash: "",
  };
  ctx.history = { length: 1, state: null };
  ctx.localStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
  ctx.sessionStorage = { getItem: () => null, setItem: () => {}, removeItem: () => {} };
  ctx.matchMedia = () => ({
    matches: false,
    media: "",
    addListener() {},
    removeListener() {},
    addEventListener() {},
    removeEventListener() {},
  });
  ctx.requestAnimationFrame = (cb) => setTimeout(() => cb(Date.now()), 0);
  ctx.cancelAnimationFrame = (id) => clearTimeout(id);
  ctx.addEventListener = () => {};
  ctx.removeEventListener = () => {};

  // spNK g() 会检查一批 DOM 原生函数的 toString，用以发现 monkey patch；
  // 这里的桩只需要存在且 toString 为原生形态即可。
  const nativeFn = (name, fn) => {
    const f = fn || function () {};
    try {
      Object.defineProperty(f, "name", { value: name, configurable: true });
    } catch (e) {
      /* ignore */
    }
    return f;
  };
  ctx.XMLHttpRequest = function XMLHttpRequest() {};
  ctx.XMLHttpRequest.prototype.open = function open() {
    return nativeFn("open");
  };
  ctx.HTMLCanvasElement = function HTMLCanvasElement() {};
  ctx.HTMLCanvasElement.prototype.getContext = function getContext() {
    return null;
  };
  ctx.HTMLCanvasElement.prototype.toDataURL = function toDataURL() {
    return "";
  };
  ctx.HTMLCanvasElement.prototype.toBlob = function toBlob() {};
  ctx.HTMLCanvasElement.prototype.captureStream = function captureStream() {};
  ctx.HTMLCanvasElement.prototype.transferControlToOffscreen = function transferControlToOffscreen() {};
  ctx.CanvasRenderingContext2D = function CanvasRenderingContext2D() {};
  for (const m of ["drawImage", "getImageData", "putImageData", "createImageData", "fillText", "fillRect"]) {
    ctx.CanvasRenderingContext2D.prototype[m] = function () {};
  }
  ctx.HTMLImageElement = function HTMLImageElement() {};
  Object.defineProperty(ctx.HTMLImageElement.prototype, "src", {
    configurable: true,
    get: function () {
      return "";
    },
    set: function (v) {},
  });
  ctx.Blob = function Blob() {};
  ctx.WebGLRenderingContext = function WebGLRenderingContext() {};
  for (const m of ["readPixels", "getParameter", "getExtension"]) {
    ctx.WebGLRenderingContext.prototype[m] = function () {};
  }
  ctx.Image = function Image() {};
  ctx.OffscreenCanvas = undefined;
  ctx.URL.createObjectURL = function createObjectURL() {
    return "";
  };
  ctx.URL.revokeObjectURL = function revokeObjectURL() {};

  ctx.document = {
    cookie: "",
    referrer: "",
    title: "哔哩哔哩漫画",
    domain: "manga.bilibili.com",
    readyState: "complete",
    visibilityState: "visible",
    hidden: false,
    documentElement: {
      style: {},
      clientWidth: 1512,
      clientHeight: 945,
      scrollWidth: 1512,
      scrollHeight: 945,
      lang: "zh-CN",
    },
    body: { clientWidth: 1512, clientHeight: 945, style: {}, appendChild() {}, removeChild() {} },
    head: { appendChild() {}, removeChild() {}, children: [] },
    createElement(tag) {
      const el = {
        tagName: String(tag).toUpperCase(),
        style: {},
        width: 0,
        height: 0,
        clientWidth: 0,
        clientHeight: 0,
        attributes: [],
        setAttribute() {},
        getAttribute() {
          return null;
        },
        removeAttribute() {},
        appendChild() {},
        removeChild() {},
        addEventListener() {},
        removeEventListener() {},
        getBoundingClientRect: () => ({ x: 0, y: 0, width: 0, height: 0, top: 0, left: 0, right: 0, bottom: 0 }),
        getContext(kind) {
          if (kind === "2d") return make2d(el);
          return null;
        },
        toDataURL: () =>
          "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
        innerHTML: "",
        textContent: "",
      };
      return el;
    },
    getElementById: () => null,
    querySelector: () => null,
    querySelectorAll: () => [],
    createTextNode: (t) => ({ textContent: t }),
    hasFocus: () => true,
  };
  function make2d(el) {
    return {
      canvas: el,
      fillStyle: "",
      strokeStyle: "",
      globalAlpha: 1,
      lineWidth: 1,
      font: "10px sans-serif",
      textBaseline: "alphabetic",
      fillRect() {},
      strokeRect() {},
      clearRect() {},
      beginPath() {},
      closePath() {},
      moveTo() {},
      lineTo() {},
      arc() {},
      fill() {},
      stroke() {},
      fillText() {},
      strokeText() {},
      measureText(t) {
        return { width: String(t).length * 5 };
      },
      save() {},
      restore() {},
      translate() {},
      rotate() {},
      scale() {},
      setTransform() {},
      transform() {},
      getImageData(x, y, w, h) {
        return { data: new Uint8ClampedArray(w * h * 4), width: w, height: h };
      },
      putImageData() {},
      drawImage() {},
      createLinearGradient() {
        return { addColorStop() {} };
      },
    };
  }
  return vm.createContext(ctx);
}

/** 自实现站点 F4EO 模块（wasm 核心包装），接口与站点模块一致 */
function makeCore(ctx, wasmBytes) {
  let inst = null;
  let fixedPtr = 0;
  let fixedSize = 0;
  function ensure() {
    if (!inst) {
      const mod = new ctx.WebAssembly.Module(wasmBytes);
      const i = new ctx.WebAssembly.Instance(mod, {});
      inst = i.exports;
    }
    return inst;
  }
  function withInput(minSize, writer, op, arg1, arg2, reader) {
    const ex = ensure();
    const big = minSize > 1048576;
    if (!big && fixedSize < minSize) {
      if (fixedSize) ex.dealloc(fixedPtr, fixedSize);
      fixedSize = Math.max(256, 2 ** Math.ceil(Math.log2(Math.max(1, minSize))));
      fixedPtr = ex.alloc(fixedSize);
    }
    const ptr = big ? ex.alloc(minSize) : fixedPtr;
    try {
      const written = writer(new ctx.Uint8Array(ex.memory.buffer, ptr, minSize));
      const code = ex.execute(op, ptr, written, arg1, arg2);
      const out = new ctx.Uint8Array(ex.memory.buffer, ex.result_ptr(), ex.result_len());
      if (code) throw new Error(new ctx.TextDecoder().decode(out));
      return reader(out);
    } finally {
      if (big) ex.dealloc(ptr, minSize);
    }
  }
  const te = new ctx.TextEncoder();
  const td = new ctx.TextDecoder();
  return {
    loadCore: async () => {},
    assertCoreReady: () => ensure(),
    runBytes: (op, data, a = 0, b = 0) =>
      withInput(
        Math.max(1, data.length),
        (mem) => {
          mem.set(data);
          return data.length;
        },
        op,
        a,
        b,
        (o) => o.slice()
      ),
    encodeString: (op, str) =>
      withInput(
        Math.max(1, 3 * str.length),
        (mem) => te.encodeInto(str, mem).written,
        op,
        0,
        0,
        (o) => td.decode(o)
      ),
    withInput,
  };
}

function loadSpNK(ctx, wasmBytes, meta) {
  const req = function (id) {
    if (id === "F4EO") return { c: () => makeCore(ctx, wasmBytes) };
    if (id === "nPab") return meta.wasmName;
    throw new Error("spNK 引用了未知模块：" + id);
  };
  req.r = () => {};
  req.d = (target, getters) => {
    for (const [k, g] of Object.entries(getters)) {
      Object.defineProperty(target, k, { get: g, enumerable: true });
    }
  };
  req.b = meta.base;
  req.p = meta.base;
  const body = fs.readFileSync(cacheFile(meta.spNKFile), "utf8");
  const fn = vm.runInContext("(function(t,n){" + body + "\n})", ctx, { filename: meta.spNKFile });
  const t = {};
  fn(t, req);
  return t;
}

// ---------------------------------------------------------------- 缓存与 bootstrap

function metaPath() {
  return path.join(CACHE_DIR, "meta.json");
}
function cacheFile(name) {
  return path.join(CACHE_DIR, name);
}
function refreshFailedPath() {
  return path.join(CACHE_DIR, ".refresh-failed");
}

function loadMeta() {
  try {
    const raw = JSON.parse(fs.readFileSync(metaPath(), "utf8"));
    return raw && typeof raw === "object" ? raw : null;
  } catch (e) {
    return null;
  }
}

function saveMeta(meta) {
  ensureDir(CACHE_DIR);
  fs.writeFileSync(metaPath(), JSON.stringify(meta, null, 2));
}

function metaReady(meta) {
  if (!meta || meta.version !== META_VERSION || !meta.ready || !meta.sn) return false;
  const required = ["wasmFile", "spNKFile", "clientFile", "fingerprintFile"];
  for (const key of required) {
    if (!meta[key] || !fs.existsSync(cacheFile(meta[key]))) return false;
  }
  return true;
}

function refreshBlocked() {
  try {
    const ts = Number(fs.readFileSync(refreshFailedPath(), "utf8"));
    return Number.isFinite(ts) && Date.now() - ts < REFRESH_FAIL_TTL_MS;
  } catch (e) {
    return false;
  }
}

function markRefreshFailed() {
  try {
    ensureDir(CACHE_DIR);
    fs.writeFileSync(refreshFailedPath(), String(Date.now()));
  } catch (e) {
    /* ignore */
  }
}

function clearRefreshFailed() {
  try {
    fs.unlinkSync(refreshFailedPath());
  } catch (e) {
    /* ignore */
  }
}

async function downloadTo(url, file) {
  const buf = await fetchBinary(url);
  fs.writeFileSync(file, buf);
  return buf.length;
}

/**
 * 拉取详情页 → 脚本 → 提取 spNK 模块 / wasm / M2 SDK 脚本 / SN 候选并写入缓存。
 * 有 Cookie 时会实际打一次 ComicDetail 验证 SN，避免把错的常量写进缓存。
 */
async function bootstrap(force) {
  let meta = loadMeta();
  if (!force && metaReady(meta)) return meta;

  const html = await fetchText(DETAIL_URL);
  const scripts = parseScriptAssets(html);
  if (!scripts.biliUrl || !scripts.detailUrl) {
    throw new Error("站点详情页未找到 bili.js / detail.js（页面结构可能已改版）");
  }
  log("发现站点脚本：" + scripts.biliUrl.split("/").pop() + " / " + scripts.detailUrl.split("/").pop());
  const [biliJs, detailJs] = await Promise.all([fetchText(scripts.biliUrl), fetchText(scripts.detailUrl)]);
  const assets = extractAssets(biliJs, detailJs);

  const newMeta = {
    version: META_VERSION,
    ready: false,
    base: assets.base,
    biliJs: safeName(scripts.biliUrl, "bili.js"),
    detailJs: safeName(scripts.detailUrl, "detail.js"),
    wasmName: assets.wasmName,
    wasmFile: safeName(assets.wasmName, "manga.wasm"),
    spNKFile: "spNK.body.js",
    fingerprintName: assets.fingerprintName,
    fingerprintFile: safeName(assets.fingerprintName, "fingerprint.js"),
    clientName: assets.clientName,
    clientFile: safeName(assets.clientName, "client.js"),
    cryptoUrl: assets.cryptoUrl,
    cryptoFile: assets.cryptoFile ? safeName(assets.cryptoFile, "crypto.js") : "",
    snCandidates: assets.snCandidates,
    sn: "",
    updatedAt: new Date().toISOString(),
  };

  ensureDir(CACHE_DIR);
  fs.writeFileSync(cacheFile(newMeta.spNKFile), assets.spNKBody);
  log(
    "下载站点资源：wasm=" +
      newMeta.wasmName +
      " fingerprint=" +
      newMeta.fingerprintName +
      " client=" +
      newMeta.clientName
  );
  await downloadTo(assets.base + assets.wasmName, cacheFile(newMeta.wasmFile));
  await downloadTo(
    assets.base + "static/protection/" + assets.fingerprintName,
    cacheFile(newMeta.fingerprintFile)
  );
  await downloadTo(assets.base + "static/protection/" + assets.clientName, cacheFile(newMeta.clientFile));
  if (assets.cryptoUrl) {
    try {
      await downloadTo(assets.cryptoUrl, cacheFile(newMeta.cryptoFile));
    } catch (e) {
      log("CryptoJS 下载失败，跳过：" + (e && e.message ? e.message : e));
      newMeta.cryptoFile = "";
    }
  }

  // 确定 x-bili-data-sn：有 Cookie 时用真实 ComicDetail 请求逐个试候选
  const envSn = (process.env.MANGA_SN || "").trim();
  if (envSn) {
    newMeta.sn = envSn;
  } else if (cookieHeader()) {
    let lastError = "";
    for (const candidate of newMeta.snCandidates) {
      try {
        const testMeta = Object.assign({}, newMeta, { sn: candidate });
        const rt = await runtime(testMeta);
        const res = await sendTwirp("ComicDetail", { comic_id: 25969 }, 25969, candidate, rt, {});
        if (!res.error) {
          newMeta.sn = candidate;
          break;
        }
        lastError = res.error;
      } catch (e) {
        lastError = e && e.message ? e.message : String(e);
      }
    }
    if (!newMeta.sn) {
      throw new Error("无法验证 x-bili-data-sn（" + (lastError || "未知错误") + "）");
    }
  } else {
    newMeta.sn = newMeta.snCandidates[0];
    log("未提供 MANGA_COOKIE，跳过 x-bili-data-sn 验证，使用 " + newMeta.sn);
  }

  newMeta.ready = true;
  newMeta.updatedAt = new Date().toISOString();
  saveMeta(newMeta);
  clearRefreshFailed();
  RUNTIME_CACHE = null;
  log("站点资源已缓存（sn=" + newMeta.sn + "）");
  return newMeta;
}

let RUNTIME_CACHE = null;

/** 构造站点 M2 运行时：加载浏览器桩里的 M2 SDK 脚本，并注入自实现 wasm 核心 */
async function runtime(meta) {
  const stamp = meta.version + "|" + meta.sn + "|" + meta.updatedAt;
  if (RUNTIME_CACHE && RUNTIME_CACHE.stamp === stamp) return RUNTIME_CACHE;
  const wasmBytes = fs.readFileSync(cacheFile(meta.wasmFile));
  const ctx = createContext(wasmBytes);
  if (meta.cryptoFile) {
    const cryptoPath = cacheFile(meta.cryptoFile);
    if (fs.existsSync(cryptoPath)) {
      vm.runInContext(fs.readFileSync(cryptoPath, "utf8"), ctx, { filename: meta.cryptoFile });
    } else {
      log("缺少 CryptoJS 缓存文件，跳过加载：" + meta.cryptoFile);
    }
  }
  vm.runInContext(fs.readFileSync(cacheFile(meta.fingerprintFile), "utf8"), ctx, {
    filename: meta.fingerprintFile,
  });
  vm.runInContext(fs.readFileSync(cacheFile(meta.clientFile), "utf8"), ctx, { filename: meta.clientFile });
  const spNK = loadSpNK(ctx, wasmBytes, meta);
  if (!ctx.CdnCryptoSDK || typeof ctx.CdnCryptoSDK.installSDK !== "function") {
    throw new Error("站点 M2 SDK 加载失败：window.CdnCryptoSDK.installSDK 不存在（脚本版本可能不匹配）");
  }
  const client = ctx.CdnCryptoSDK.installSDK(spNK, {
    format: "sdk",
    loadLegacy: async () => {
      throw new Error("当前签名器不加载旧版竞态脚本");
    },
  });
  if (!client || typeof client.m2 !== "function") {
    throw new Error("站点 M2 SDK 初始化失败：installSDK 未返回 m2 函数");
  }
  const cookie = cookieHeader();
  ctx.document.cookie = cookie;
  ctx.MC = parseCookies(cookie);
  // detail.js 会在页面启动时用 JSON.stringify({csClear,csTable,detail}) 写这个全局变量
  ctx.z7_l9bt98 = JSON.stringify({ csClear: true, csTable: true, detail: {} });
  RUNTIME_CACHE = { stamp, meta, ctx, spNK, client };
  return RUNTIME_CACHE;
}

/** 生成一条 m2：seed 的包装格式与站点 detail.js 的 _0x477eb0 保持一致 */
async function makeM2(rt, seed) {
  const ctx = rt.ctx;
  const key = String(seed) + "_" + Date.now().toString().slice(-4) + Math.floor(1000 * Math.random());
  if (!ctx.d3_m4s2gd) ctx.d3_m4s2gd = {};
  ctx.d3_m4s2gd[key] = String(seed);
  const m2 = await rt.client.m2(key);
  if (!m2 || typeof m2 !== "string") {
    throw new Error("生成 m2 失败：" + (m2 === "" ? "空结果" : String(m2).slice(0, 120)));
  }
  return m2;
}

// ---------------------------------------------------------------- Twirp

/** 按站点约定组装请求体（带 m2）、签名、POST 并解密响应；不触发 bootstrap */
async function sendTwirp(method, payload, seedId, sn, rt, options) {
  const opts = options || {};
  const bodyObj = Object.assign({}, payload);
  if (opts.m2 !== false && seedId !== undefined && seedId !== null) {
    bodyObj.m2 = await makeM2(rt, seedId);
  }
  const body = JSON.stringify(bodyObj);
  const sign = await rt.spNK.I(CANONICAL_QUERY, body);
  const urlPath = "/twirp/comic.v1.Comic/" + method + URL_SUFFIX.replace("{sign}", encodeURIComponent(sign));
  let res;
  try {
    res = await request(
      MANGA_ORIGIN + urlPath,
      {
        method: "POST",
        headers: {
          "Content-Type": "application/json;charset=UTF-8",
          Referer: MANGA_ORIGIN + "/",
          Origin: MANGA_ORIGIN,
          "Content-Length": Buffer.byteLength(body),
          "x-bili-data-sn": sn,
          Cookie: cookieHeader(),
        },
      },
      body
    );
  } catch (e) {
    return { error: "网络请求失败：" + (e && e.message ? e.message : String(e)) };
  }
  let json;
  try {
    json = JSON.parse(res.buf.toString("utf8"));
  } catch (e) {
    return { error: "响应不是 JSON（HTTP " + res.status + "）：" + res.buf.toString("utf8").slice(0, 120) };
  }
  if (res.status !== 200) {
    return {
      error: "HTTP " + res.status + (json && json.msg ? "：" + json.msg : ""),
      code: json && json.code,
      msg: json && json.msg,
    };
  }
  if (json.bytesData) {
    try {
      const data = await rt.spNK.D(urlPath, json.bytesData, buvid3(), "web", body);
      return { data: data };
    } catch (e) {
      return {
        error: "响应解密失败：" + (e && e.message ? e.message : String(e)),
        code: json.code,
        msg: json.msg,
      };
    }
  }
  if (opts.allowPlaintext && json.code === 0 && json.data !== undefined && json.data !== null) {
    return { data: json.data, plaintext: true };
  }
  return {
    error: "服务端未返回密文（code=" + json.code + ", msg=" + (json.msg || "") + "）",
    code: json.code,
    msg: json.msg,
    // 错误的 x-bili-data-sn 会返回 code=0 + 空 bytesData，同样算被站点拒绝
    rejected: json.code === 0 || json.code === 99,
  };
}

/**
 * 发一次业务请求；若被拒（code=99，通常是站点资源/SN 过期）则强制刷新一次站点资源再重试。
 * 刷新失败的 10 分钟内不再重复拉取整站脚本，避免无效请求反复下载几 MB 静态资源。
 */
async function callTwirp(method, payload, seedId, options) {
  let meta = await bootstrap(false);
  let rt = await runtime(meta);
  let res = await sendTwirp(method, payload, seedId, meta.sn, rt, options);
  // 没带 Cookie 时被拒是预期结果，刷新站点资源也没用，别白下几 MB
  if (res.error && res.rejected && cookieHeader() && !refreshBlocked()) {
    log("请求被拒绝（code=" + res.code + "），重新获取站点资源并重试一次");
    try {
      const fresh = await bootstrap(true);
      rt = await runtime(fresh);
      const again = await sendTwirp(method, payload, seedId, fresh.sn, rt, options);
      if (!again.error) {
        clearRefreshFailed();
        return again.data;
      }
      res = again;
      if (again.rejected) markRefreshFailed();
    } catch (e) {
      markRefreshFailed();
      log("重新获取站点资源失败：" + (e && e.message ? e.message : e));
    }
  }
  if (res.error) throw new Error(method + " 失败：" + res.error);
  return res.data;
}

// ---------------------------------------------------------------- 业务命令

async function comicDetail(params) {
  const id = Number(params.comic_id || params.media_id);
  if (!id) throw new Error("缺少 comic_id");
  return { data: await callTwirp("ComicDetail", { comic_id: id }, id, {}) };
}

async function imageIndex(params) {
  const id = Number(params.ep_id);
  if (!id) throw new Error("缺少 ep_id");
  return { data: await callTwirp("GetImageIndex", { ep_id: id }, id, {}) };
}

/**
 * 生成客户端 ECDH P-256 密钥对。
 *
 * - `m1`：公钥 raw 点（65 字节）的 base64，ImageToken 请求体用它，服务端据此加密原图；
 * - `key`：私钥 JWK JSON 的 base64，解密加密原图时交给站点 wasm。
 *
 * 两者必须来自同一对密钥——服务端只会用 m1 对应的私钥加密，换一对就解不出来。
 */
async function generateEcdhKeyPair() {
  const subtle = crypto.webcrypto.subtle;
  const pair = await subtle.generateKey({ name: "ECDH", namedCurve: "P-256" }, true, ["deriveKey", "deriveBits"]);
  const raw = await subtle.exportKey("raw", pair.publicKey);
  const jwk = await subtle.exportKey("jwk", pair.privateKey);
  return {
    m1: Buffer.from(raw).toString("base64"),
    key: Buffer.from(JSON.stringify(jwk)).toString("base64"),
  };
}

async function imageTokenForImages(images) {
  const paths = images.map((i) => i.path);
  if (!paths.length) throw new Error("该话没有页面");
  const pair = await generateEcdhKeyPair();
  const list = await callTwirp(
    "ImageToken",
    { urls: JSON.stringify(paths), m1: pair.m1 },
    undefined,
    {}
  );
  let items = list;
  if (items && !Array.isArray(items) && Array.isArray(items.list)) items = items.list;
  if (!Array.isArray(items)) throw new Error("ImageToken 返回格式异常");
  const data = items.map((item) =>
    Object.assign({}, item, { complete_url: withCdnCode(item.complete_url || item.url || "") })
  );
  return { data, m1: pair.m1, key: pair.key };
}

/** ImageToken：body 为明文 {urls, m1}，m1 = 客户端 ECDH P-256 公钥 raw 点的 base64 */
async function imageToken(params) {
  const id = Number(params.ep_id);
  if (!id) throw new Error("缺少 ep_id");
  const index = await imageIndex(params);
  const images = (index.data && index.data.images) || [];
  return await imageTokenForImages(images);
}

/**
 * 给 CDN 直链补上 `code=DanmakuInfo`。
 *
 * 实测：`mangaup.hdslb.com`（原图 CDN）对不带该参数的请求直接返回
 * `400 {"code":250617,"msg":"图片获取失败"}`；浏览器阅读器请求这些图片时也带了这个参数。
 * 补上之后同一条直链立即返回 200 + 原始密文/图片。
 */
function withCdnCode(url) {
  if (!url || /[?&]code=/.test(url)) return url;
  return url + (url.includes("?") ? "&" : "?") + "code=DanmakuInfo";
}

/** 一话的完整页面清单（ImageIndex + ImageToken 合并），供下载器直接使用 */
async function chapterPages(params) {
  const epId = Number(params.ep_id);
  if (!epId) throw new Error("缺少 ep_id");
  const index = await imageIndex(params);
  const images = (index.data && index.data.images) || [];
  if (!images.length) throw new Error("该话没有页面");
  const token = await imageTokenForImages(images);
  const tokens = token.data || [];
  const pages = images.map((img, i) => {
    const t = tokens[i] || {};
    return {
      index: i,
      path: img.path,
      url: withCdnCode(t.complete_url || t.url || ""),
      x: img.x || 0,
      y: img.y || 0,
      size: t.size || 0,
      token_path: t.path || "",
      // ImageToken 用 hit_encrpyt 标记「加密原图」（mangaup.hdslb.com + cpx）
      encrypted: !!t.hit_encrpyt,
    };
  });
  return { ep_id: epId, count: pages.length, key: token.key, pages: pages };
}

/** 关键词搜索漫画（Comic/Search），供「添加视频源 → 漫画」按名字挑作品 */
async function searchComic(params) {
  const keyword = String(params.keyword || params.key_word || "").trim();
  if (!keyword) throw new Error("缺少搜索关键词");
  const pageNum = Math.max(1, Number(params.page || params.page_num || 1) || 1);
  const pageSize = Math.min(50, Math.max(1, Number(params.page_size || 20) || 20));
  const payload = {
    key_word: keyword,
    page_num: pageNum,
    page_size: pageSize,
    search_type: Number(params.search_type || 0) || 0,
  };
  const data = await callTwirp("Search", payload, pageNum * 7919 + pageSize, { allowPlaintext: true });
  const list = Array.isArray(data) ? data : (data && (data.list || data.comics || data.result)) || [];
  const total =
    data && typeof data === "object" && !Array.isArray(data)
      ? data.total_num ?? data.total ?? list.length
      : list.length;
  return { keyword: keyword, page: pageNum, page_size: pageSize, total: total, list: list };
}

async function download(params) {
  if (!params.url) throw new Error("缺少 url");
  const buf = await fetchBinary(params.url);
  if (params.out) {
    ensureDir(path.dirname(params.out));
    fs.writeFileSync(params.out, buf);
  }
  return { bytes: buf.length, format: sniffFormat(buf), out: params.out || null };
}

function toBuffer(value) {
  if (Buffer.isBuffer(value)) return value;
  if (ArrayBuffer.isView(value)) return Buffer.from(value.buffer, value.byteOffset, value.byteLength);
  if (value && value.buffer && typeof value.byteLength === "number") {
    return Buffer.from(value.buffer, value.byteOffset || 0, value.byteLength);
  }
  if (value && typeof value.length === "number") return Buffer.from(value);
  return Buffer.from(value);
}

/**
 * 抓取一页图片，命中「加密原图」时用站点 wasm 解密。
 *
 * 站点对加密原图（mangaup.hdslb.com + cpx）按响应逐次改写载荷：首字节固定 0x08，
 * 本地解不开，只能交给站点 SDK 的图片解密函数（installSDK 之后由 spNK.a0() 装到全局）：
 *
 *   await spNK.a0()
 *   globalThis.a1_h17mj9(key, cipherBytes, url, 3) -> {code:0,bcode:0,msg:"",data:Uint8Array}
 *
 * 两个坑：
 * 1. 第 4 个参数必须是数字 3，类型不对会走错解密表；
 * 2. key 必须与 ImageToken 那次请求的 m1 配对，所以要把 chapter-pages 返回的 key 带过来。
 */
async function fetchImage(params) {
  if (!params.url) throw new Error("缺少 url");
  if (!params.key) throw new Error("缺少 key（ImageToken 的 ECDH 私钥）");
  const meta = await bootstrap(false);
  const rt = await runtime(meta);
  const buf = await fetchBinary(params.url);
  const encrypted = buf.length > 0 && buf[0] === 0x08 && sniffFormat(buf) === "unknown";
  let bytes = buf;
  if (encrypted) {
    if (typeof rt.spNK.a0 === "function") await rt.spNK.a0();
    const decryptImage = rt.ctx.a1_h17mj9;
    if (typeof decryptImage !== "function") {
      throw new Error("站点 SDK 未提供图片解密函数（a1_h17mj9）");
    }
    const out = await decryptImage(params.key, new Uint8Array(buf), params.url, 3);
    if (!out || typeof out !== "object") throw new Error("图片解密失败：站点 SDK 没有返回结果");
    if (out.code !== 0) {
      throw new Error(
        "图片解密失败：code=" + out.code + " bcode=" + (out.bcode || 0) + (out.msg ? " " + out.msg : "")
      );
    }
    if (!out.data || !out.data.length) throw new Error("图片解密结果缺少 data 字段");
    bytes = toBuffer(out.data);
  }
  const format = sniffFormat(bytes);
  if (format === "unknown") {
    throw new Error(
      "拿到的不是图片（" + bytes.length + " 字节，首 4 字节 " + bytes.slice(0, 4).toString("hex") + "）"
    );
  }
  if (params.out) {
    ensureDir(path.dirname(params.out));
    fs.writeFileSync(params.out, bytes);
  }
  return {
    bytes: bytes.length,
    cipher_bytes: encrypted ? buf.length : 0,
    format: format,
    encrypted: encrypted,
    out: params.out || null,
  };
}

function sniffFormat(buf) {
  const magic = buf.slice(0, 4).toString("hex");
  if (magic.indexOf("ffd8ff") === 0) return "jpeg";
  if (buf.slice(4, 12).toString("ascii") === "ftypavif") return "avif";
  if (buf.slice(0, 4).toString("ascii") === "RIFF") return "webp";
  if (magic.indexOf("89504e47") === 0) return "png";
  return "unknown";
}

// ---------------------------------------------------------------- CLI

const COMMANDS = {
  bootstrap: (args) => bootstrap(!!args.force),
  "comic-detail": comicDetail,
  "image-index": imageIndex,
  "image-token": imageToken,
  "chapter-pages": chapterPages,
  search: searchComic,
  download: download,
  "fetch-image": fetchImage,
};

async function runOne(cmd, args) {
  const fn = COMMANDS[cmd];
  if (!fn) throw new Error("未知子命令：" + cmd);
  return await fn(args || {});
}

function writeLineThen(line, code) {
  // 先让 stdout 真正写进管道再退出，避免 Node 在管道输出较大时被 process.exit 截断
  process.stdout.write(line + "\n", () => process.exit(code));
}

function serve() {
  const rl = readline.createInterface({ input: process.stdin, terminal: false });
  let queue = Promise.resolve();
  let stopping = false;
  rl.on("line", (line) => {
    line = line.trim();
    if (!line) return;
    if (stopping) return;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch (e) {
      process.stdout.write(JSON.stringify({ ok: false, error: "请求不是合法 JSON" }) + "\n");
      return;
    }
    if (msg.cmd === "shutdown") {
      stopping = true;
      queue = queue.then(
        () =>
          new Promise((resolve) => {
            process.stdout.write(
              JSON.stringify({ id: msg.id || null, ok: true, result: "bye" }) + "\n",
              () => process.exit(0)
            );
          })
      );
      return;
    }
    queue = queue.then(async () => {
      const reply = { id: msg.id === undefined ? null : msg.id };
      try {
        reply.ok = true;
        reply.result = await runOne(msg.cmd, msg.args);
      } catch (e) {
        reply.ok = false;
        reply.error = e && e.message ? e.message : String(e);
      }
      process.stdout.write(JSON.stringify(reply) + "\n");
    });
  });
  rl.on("close", () => {
    if (stopping) return;
    queue.then(() => process.exit(0));
  });
}

async function main() {
  const argv = process.argv.slice(2);
  const command = argv[0];
  if (command === "serve") return serve();
  if (!command || command === "--help" || command === "-h") {
    console.log(
      "用法: node manga-signer.cjs <bootstrap|comic-detail|image-index|image-token|chapter-pages|search|download|fetch-image|serve> '<json args>'"
    );
    process.exitCode = 2;
    return;
  }
  if (command === "bootstrap") {
    const meta = await runOne("bootstrap", { force: argv.includes("--force") });
    writeLineThen(
      JSON.stringify({
        ok: true,
        ready: !!meta.ready,
        sn: meta.sn,
        wasm: meta.wasmName,
        base: meta.base,
        assets: {
          fingerprint: meta.fingerprintName,
          client: meta.clientName,
          crypto: meta.cryptoUrl,
        },
      }),
      0
    );
    return;
  }
  if (!COMMANDS[command]) {
    console.log(
      "用法: node manga-signer.cjs <bootstrap|comic-detail|image-index|image-token|chapter-pages|search|download|fetch-image|serve> '<json args>'"
    );
    process.exitCode = 2;
    return;
  }
  const args = argv[1] ? JSON.parse(argv[1]) : {};
  // 契约：stdout 只输出一行紧凑 JSON（stderr 走日志），方便 Rust 侧按行解析。
  const result = await runOne(command, args);
  writeLineThen(JSON.stringify({ ok: true, result: result }), 0);
}

if (require.main === module) {
  main().catch((e) => {
    process.stdout.write(
      JSON.stringify({ ok: false, error: e && e.message ? e.message : String(e) }) + "\n",
      () => process.exit(1)
    );
    console.error("ERROR:", e && e.message ? e.message : e);
  });
}

module.exports = {
  extractModuleBody,
  extractAssets,
  parseScriptAssets,
  createContext,
  loadSpNK,
  makeCore,
  bootstrap,
  runtime,
  COMMANDS,
};
