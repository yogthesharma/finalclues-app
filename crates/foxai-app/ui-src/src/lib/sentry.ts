/**
 * Sentry for the webview (C11 §3).
 *
 * The webview only initializes Sentry when the Rust side says crash reports are
 * on (`telemetry_config`). Session replay and tracing are off, PII is off, and
 * `beforeSend`/`beforeBreadcrumb` scrub the home directory, reduce absolute
 * paths to `<path>`, strip request query strings and hashes, and drop `extra`
 * and input/console breadcrumbs. Toggling the switch in Settings takes effect
 * immediately via a `telemetry-config` event: the client is closed or
 * (re)initialized.
 *
 * The UI never talks to PostHog; usage events go through the `track` command.
 */
import * as Sentry from "@sentry/browser";

import { invoke, listen } from "./bridge";
import type { TelemetryConfig } from "./types";

/** Console output and any DOM `ui.*` breadcrumb can carry user content or
 *  selectors, so none of them are kept (C11 §1). */
function shouldDropBreadcrumb(breadcrumb: Sentry.Breadcrumb): boolean {
  const category = breadcrumb?.category ?? "";
  return category === "console" || category.startsWith("ui.");
}

/** An absolute Unix path (or a `~/` home prefix), at a token boundary, with at
 *  least two segments. */
const UNIX_PATH = /(^|[^A-Za-z0-9_\-.:~%+])(~?(?:\/[^/\s"'`(){}<>,;|]+){2,}\/?)/g;
/** A Windows `X:\…` path at a token boundary. */
const WINDOWS_PATH = /(^|[^A-Za-z0-9_\-.:~%+])([A-Za-z]:[\\/][^\s"'`(){}<>,;|]*)/g;

/** A `.rs` file under the cargo registry or this repository is our own code. */
function isRustSourceFrame(path: string): boolean {
  return (
    path.endsWith(".rs") &&
    (path.includes(".cargo/registry") ||
      path.includes("/registry/src/") ||
      path.includes("/fox-app/") ||
      path.includes(".cargo\\registry") ||
      path.includes("\\registry\\src\\") ||
      path.includes("\\fox-app\\"))
  );
}

function replacePaths(text: string, pattern: RegExp): string {
  return text.replace(pattern, (match: string, prefix: string, path: string) => {
    if (isRustSourceFrame(path)) return match;
    return `${prefix}<path>`;
  });
}

/** Home → `~`, then absolute paths → `<path>`, like the Rust side. */
export function scrubText(text: string | undefined, home: string | null): string | undefined {
  if (!text) return text;
  let out = text;
  if (home) out = out.split(home).join("~");
  out = replacePaths(out, UNIX_PATH);
  out = replacePaths(out, WINDOWS_PATH);
  return out;
}

function scrubValue(value: unknown, home: string | null): unknown {
  if (typeof value === "string") return scrubText(value, home);
  if (Array.isArray(value)) return value.map((item) => scrubValue(item, home));
  if (value && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const [key, item] of Object.entries(value as Record<string, unknown>)) {
      out[key] = scrubValue(item, home);
    }
    return out;
  }
  return value;
}

function stripQueryHash(url: string): string {
  const cut = url.search(/[?#]/);
  return cut === -1 ? url : url.slice(0, cut);
}

function beforeSend(event: Sentry.ErrorEvent, home: string | null): Sentry.ErrorEvent {
  if (event.message) event.message = scrubText(event.message, home);
  for (const exception of event.exception?.values ?? []) {
    if (exception.value) exception.value = scrubText(exception.value, home);
    for (const frame of exception.stacktrace?.frames ?? []) {
      if (frame.filename) frame.filename = scrubText(frame.filename, home);
      if (frame.abs_path) frame.abs_path = scrubText(frame.abs_path, home);
    }
  }
  for (const breadcrumb of event.breadcrumbs ?? []) {
    if (breadcrumb.message) breadcrumb.message = scrubText(breadcrumb.message, home);
    if (breadcrumb.data) {
      if (typeof breadcrumb.data.url === "string") {
        breadcrumb.data.url = stripQueryHash(breadcrumb.data.url);
      }
      breadcrumb.data = scrubValue(breadcrumb.data, home) as Record<string, unknown>;
    }
  }
  if (event.request) {
    if (event.request.url) {
      event.request.url = scrubText(stripQueryHash(event.request.url), home);
    }
    if (event.request.query_string) event.request.query_string = "";
  }
  if (event.contexts) {
    event.contexts = scrubValue(event.contexts, home) as typeof event.contexts;
  }
  // Never send `extra` (locals, arbitrary fields).
  event.extra = {};
  return event;
}

function apply(config: TelemetryConfig | null | undefined): void {
  if (!config || !config.sentryEnabled || !config.sentryDsn) {
    // Closing a client that was never opened is a no-op.
    void Sentry.close();
    return;
  }
  const home = config.home ?? null;
  Sentry.init({
    dsn: config.sentryDsn,
    release: config.release,
    environment: config.environment,
    sendDefaultPii: false,
    // Replay and tracing stay off in the desktop app.
    replaysSessionSampleRate: 0,
    replaysOnErrorSampleRate: 0,
    tracesSampleRate: 0,
    beforeBreadcrumb(breadcrumb) {
      if (shouldDropBreadcrumb(breadcrumb)) {
        return null;
      }
      return breadcrumb;
    },
    beforeSend: (event) => beforeSend(event, home),
    integrations: (integrations) =>
      integrations.filter(
        (integration) => integration.name !== "Replay" && integration.name !== "BrowserTracing",
      ),
  });
}

/** Load the current Sentry config and follow later switch changes. */
export function initWebSentry(): void {
  void invoke<TelemetryConfig>("telemetry_config")
    .then(apply)
    .catch(() => {
      /* telemetry is never fatal */
    });
  void listen<TelemetryConfig>("telemetry-config", apply);
}

/** Record a catalog event (no-op when the Rust side drops it). */
export function track(event: string, props?: Record<string, unknown>): void {
  void invoke("track", { event, props: props ?? {} }).catch(() => {
    /* telemetry is never fatal */
  });
}
