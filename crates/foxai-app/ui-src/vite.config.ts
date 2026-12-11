import { resolve } from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

/**
 * The desktop UI builds straight into `crates/foxai-app/ui`, which is the
 * Tauri `frontendDist`. `cargo build` therefore never needs Node: the built
 * output is committed and served as-is. The entry stays `overlay.html` because
 * `src/windows.rs` opens the window at that URL.
 *
 * `base: "./"` emits relative asset paths so the Tauri custom protocol serves
 * them from the dist root without an absolute-path assumption.
 */
const here = import.meta.dirname;

export default defineConfig({
  base: "./",
  plugins: [react(), tailwindcss()],
  build: {
    outDir: resolve(here, "../ui"),
    emptyOutDir: true,
    target: "safari15",
    sourcemap: false,
    rollupOptions: {
      input: {
        overlay: resolve(here, "overlay.html"),
      },
    },
  },
});
