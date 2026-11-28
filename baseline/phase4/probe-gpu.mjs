// Phase 4: which GL renderer does the headless Chromium actually get?
// Determines whether hardware GPU profiling is possible on this machine
// (WSL2: ANGLE/D3D11 may expose the Windows adapter) or whether we are
// on SwiftShader (software) — the report must not claim hardware numbers
// from software rasterization.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "apps/web/package.json"))("playwright");

function report(browser, label) {
  return browser.newPage().then(async (page) => {
    const info = await page.evaluate(() => {
      const c = document.createElement("canvas");
      const gl = c.getContext("webgl2") ?? c.getContext("webgl");
      if (!gl) return { ok: false };
      const dbg = gl.getExtension("WEBGL_debug_renderer_info");
      return {
        ok: true,
        version: gl.getParameter(gl.VERSION),
        shading: gl.getParameter(gl.SHADING_LANGUAGE_VERSION),
        vendor: dbg ? gl.getParameter(dbg.UNMASKED_VENDOR_WEBGL) : gl.getParameter(gl.VENDOR),
        renderer: dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER),
        maxTex: gl.getParameter(gl.MAX_TEXTURE_SIZE),
      };
    });
    console.log(label, JSON.stringify(info, null, 1));
    await browser.close();
  });
}

await report(await chromium.launch(), "default:");
try {
  await report(
    await chromium.launch({ args: ["--use-gl=angle", "--use-angle=d3d11", "--enable-gpu-rasterization", "--ignore-gpu-blocklist"] }),
    "angle-d3d11:",
  );
} catch (e) {
  console.log("angle-d3d11: launch failed:", String(e).slice(0, 200));
}
