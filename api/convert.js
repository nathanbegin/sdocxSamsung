// Lance le moteur sdocx2pdf (binaire Linux compilé au build) sur un .sdocx déjà envoyé dans Blob.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { copyFile, chmod, writeFile, readFile, rm, mkdtemp } from "node:fs/promises";
import { existsSync } from "node:fs";
import path from "node:path";
import os from "node:os";
import { put, del, list } from "@vercel/blob";

const run = promisify(execFile);
const BIN_SRC = path.join(process.cwd(), "bin", "sdocx2pdf");
const BIN = path.join(os.tmpdir(), "sdocx2pdf");

const isBlobUrl = (u) => {
  try {
    const h = new URL(u).hostname;
    return new URL(u).protocol === "https:" && h.endsWith(".blob.vercel-storage.com");
  } catch { return false; }
};

async function ensureBin() {
  if (!existsSync(BIN)) {
    await copyFile(BIN_SRC, BIN);
    await chmod(BIN, 0o755);
  }
}

const stripAnsi = (s) => s.replace(/\x1b\[[0-9;]*[A-Za-z]/g, "");

function parseLog(stderr, ok) {
  const log = [];
  let info = null;
  let inErr = false;
  for (const raw of stderr.split(/\r?\n/)) {
    const line = stripAnsi(raw);
    if (!line.trim() || line.startsWith("This is sdocx2pdf")) continue;
    const m = line.match(/^\S+ (WARN|ERROR|INFO|DEBUG|TRACE) \[[^\]]*\] (.*)$/);
    if (m) {
      const [, lv, text] = m;
      if (text.startsWith("Opened ") && !info) info = text;
      const detail = lv === "DEBUG" || lv === "TRACE";
      log.push({ level: lv === "WARN" ? "warn" : lv === "ERROR" ? "error" : "info", text, detail });
    } else if (/^(Encountered an error|Got this error|Tried opening)/.test(line)) {
      inErr = true;
      log.push({ level: "error", text: line });
    } else if (inErr || !ok) {
      log.push({ level: "error", text: line.trim() });
    } else {
      log.push({ level: "info", text: line, detail: true });
    }
  }
  return { log, info };
}

async function cleanupOld() {
  try {
    const { blobs } = await list({ prefix: "out/", limit: 200 });
    const old = blobs.filter((b) => Date.now() - new Date(b.uploadedAt).getTime() > 3600e3).map((b) => b.url);
    if (old.length) await del(old);
  } catch {}
}

export default async function handler(req, res) {
  if (req.method !== "POST") return res.status(405).end();
  const b = req.body || {};
  const action = b.action;

  try {
    if (action === "cleanup") {
      for (const u of b.urls || []) if (isBlobUrl(u)) await del(u);
      return res.status(200).json({ ok: true });
    }

    if (!isBlobUrl(b.url)) return res.status(400).json({ error: "URL invalide" });
    await ensureBin();

    const dir = await mkdtemp(path.join(os.tmpdir(), "job-"));
    const input = path.join(dir, "in.sdocx");
    const output = path.join(dir, "out.pdf");
    try {
      const r = await fetch(b.url);
      if (!r.ok) throw new Error(`Lecture du fichier envoyé impossible (${r.status})`);
      await writeFile(input, Buffer.from(await r.arrayBuffer()));

      const env = { ...process.env, NO_COLOR: "1" };
      const opts = { env, timeout: 280000, maxBuffer: 64 * 1024 * 1024 };

      if (action === "layers") {
        let stdout = "";
        try { ({ stdout } = await run(BIN, ["--list-layers", input], opts)); } catch (e) { stdout = e.stdout || ""; }
        const layers = stdout.split("\n").filter((l) => l.startsWith("LAYER\t")).map((l) => {
          const [, index, visible, objects, ...name] = l.split("\t");
          return { index: +index, visible: visible === "1", objects: +objects, name: name.join("\t").trim() || `Calque ${index}` };
        });
        return res.status(200).json({ layers });
      }

      if (action === "convert") {
        const args = [];
        if (b.split === "auto") args.push("--auto-split");
        else if (["iso-portrait", "iso-landscape"].includes(b.split)) args.push("--basic-split", b.split);
        if (b.white) args.push("--white-background");
        const hide = (b.hide || []).map(Number).filter((n) => Number.isInteger(n) && n > 0);
        if (hide.length) args.push("--hide-layers", hide.join(","));
        for (const [k, flag] of [["pen", "--pen-width-multiplier"], ["marker", "--marker-width-multiplier"]]) {
          const v = Number(b[k]);
          if (v >= 0.01 && v <= 10) args.push(flag, String(v));
        }
        args.push(input, output);

        let stderr = "", ok = true;
        try { ({ stderr } = await run(BIN, args, opts)); } catch (e) { ok = false; stderr = e.stderr || String(e.message); }
        const { log, info } = parseLog(stderr, ok);
        if (!ok || !existsSync(output)) {
          if (!log.some((l) => l.level === "error")) log.push({ level: "error", text: "La conversion a échoué sans message." });
          return res.status(200).json({ ok: false, log, info });
        }
        const pdf = await readFile(output);
        const name = String(b.name || "note").replace(/\.[^.]+$/, "").replace(/[^\w.\-]+/g, "_").slice(0, 80) || "note";
        const blob = await put(`out/${name}.pdf`, pdf, { access: "public", addRandomSuffix: true, contentType: "application/pdf", multipart: pdf.length > 8e6 });
        await del(b.url).catch(() => {});
        cleanupOld();
        return res.status(200).json({ ok: true, pdfUrl: blob.url, size: pdf.length, log, info });
      }
      return res.status(400).json({ error: "Action inconnue" });
    } finally {
      rm(dir, { recursive: true, force: true }).catch(() => {});
    }
  } catch (e) {
    res.status(500).json({ error: String(e.message || e) });
  }
}
