import "@fontsource/funnel-sans/400.css";
import "@fontsource/funnel-sans/500.css";
import "@fontsource/funnel-sans/600.css";
import "@fontsource/funnel-display/400.css";
import "@fontsource/funnel-display/500.css";
import "@fontsource/dm-mono/400.css";
import "@fontsource/dm-mono/500.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App";
import { initWebSentry } from "./lib/sentry";
import "./styles/globals.css";

// Crash reports (C11): only starts when the Rust side says they are on.
initWebSentry();

const container = document.getElementById("root");
if (!container) {
  throw new Error("missing #root");
}

createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
