/* This file is generated and managed by tsync */

export interface ApiErrorResponse {
  error: string;
  code: string;
  status: number;
}

export interface HealthResponse {
  status: string;
  version: string;
  engine: string;
  active_sessions: number;
  active_session_id?: string;
}

export interface CreateSessionRequest {
  url?: string;
  engine?: string;
  persona?: string;
  headless?: boolean;
  proxy?: string;
}

export interface SessionSummary {
  id: string;
  engine: string;
  persona: string;
  headless: boolean;
  current_url: string;
  title: string;
  created_at_epoch_ms: number;
  network_events_count: number;
  is_active: boolean;
}

export interface SessionListResponse {
  active_session_id?: string;
  sessions: Array<SessionSummary>;
}

export interface DeleteSessionResponse {
  closed: boolean;
  id: string;
}

export interface NetworkEventView {
  method: string;
  status: number;
  url: string;
  resource_type: string;
  time_ms: number;
  size: number;
}

export interface LogEventView {
  level: string;
  source: string;
  text: string;
  url: string;
  timestamp_ms: number;
}

export interface NetworkEventsResponse {
  session_id?: string;
  events: Array<NetworkEventView>;
  total_bytes: number;
  logs: Array<LogEventView>;
}

export interface ConvertRequest {
  source: string;
  language?: string;
  test_name: string;
}

export interface ConvertResponse {
  rust: string;
  diagnostics: Array<DiagnosticView>;
  is_complete: boolean;
}

export interface DiagnosticView {
  line: number;
  severity: string;
  message: string;
}

export interface ExtractRequest {
  url?: string;
  html?: string;
  session_id?: string;
}

export interface MetadataView {
  title?: string;
  description?: string;
  keywords: Array<string>;
  canonical_url?: string;
  favicon?: string;
  author?: string;
  language?: string;
  charset?: string;
  og_title?: string;
  og_description?: string;
  og_image?: string;
  og_url?: string;
  og_type?: string;
  og_site_name?: string;
  twitter_card?: string;
  twitter_title?: string;
  twitter_description?: string;
  twitter_image?: string;
}

export interface ExtractResponse {
  markdown: string;
  tables: Array<TableView>;
  metadata?: MetadataView;
  html_bytes: number;
  markdown_bytes: number;
}

export interface TableView {
  headers: Array<string>;
  rows: Array<Array<string>>;
}

export interface ActionRunRequest {
  url?: string;
  session_id?: string;
  engine?: string;
  persona?: string;
  headless?: boolean;
  proxy?: string;
  action?: string;
  selector?: string;
  value?: string;
}

export interface ActionRunResponse {
  success: boolean;
  session_id: string;
  url: string;
  title: string;
  status: number;
  elapsed_ms: number;
  message: string;
  output?: string;
  network_events: Array<NetworkEventView>;
}

export interface ScreenshotRequest {
  session_id?: string;
  url?: string;
  filename?: string;
}

export interface ScreenshotResponse {
  success: boolean;
  session_id?: string;
  path: string;
  bytes: number;
  image_base64: string;
  data_url: string;
}

export interface SolveCaptchaRequest {
  session_id?: string;
  url?: string;
}

export interface SolveCaptchaResponse {
  success: boolean;
  solved: boolean;
  session_id?: string;
  captcha?: string;
  evidence?: string;
  attempts: number;
  message: string;
}

export interface CrawlerRequest {
  url: string;
  max_depth?: number;
  max_pages?: number;
  same_origin?: boolean;
  use_sitemap?: boolean;
}

export interface CrawledPage {
  url: string;
  depth: number;
  title: string;
  links_count: number;
  status: number;
}

export interface CrawlerResponse {
  pages_count: number;
  frontier_remaining: number;
  sitemap_urls_discovered: number;
  urls: Array<string>;
  pages: Array<CrawledPage>;
}

export interface MultiLoginAccountRequest {
  username: string;
  role: string;
  os: string;
  password?: string;
  username_selector?: string;
  password_selector?: string;
  submit_selector?: string;
}

export interface MultiLoginRunRequest {
  url: string;
  engine?: string;
  accounts: Array<MultiLoginAccountRequest>;
}

export interface MultiLoginSessionResult {
  username: string;
  role: string;
  os: string;
  context_id: string;
  authenticated: boolean;
  status_code: number;
  cookies: Array<CookieView>;
  elapsed_ms: number;
  message: string;
}

export interface CookieView {
  name: string;
  value: string;
  domain: string;
  path: string;
}

export interface MultiLoginRunResponse {
  total_accounts: number;
  successful_logins: number;
  sessions: Array<MultiLoginSessionResult>;
}
