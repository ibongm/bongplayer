import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// In a plain browser the interface talks to `cargo run -p bp-core --example serve`.
const core = { target: "http://127.0.0.1:5180" };

export default defineConfig({
  root: "ui",
  plugins: [react()],
  clearScreen: false,
  build: { outDir: "../dist", emptyOutDir: true, target: "chrome110" },
  server: { port: 5173, strictPort: true, proxy: { "/call": core, "/wave": core, "/events": core } },
});
