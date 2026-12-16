// ComfyChanpuru Web (WASM) — minimal glue over the dependency-free
// `comfyc_wasm.wasm` module (extern "C" ABI: alloc/free/compile).
'use strict';

const $ = (id) => document.getElementById(id);
const enc = new TextEncoder();
const dec = new TextDecoder();

const SAMPLE_SOURCE = `use comfy.nodes as n;

pub graph classical_upscale() -> Image {
    let img = n.LoadImage(image = "example.png");
    let up = n.ImageScaleBy(image = img.image, upscale_method = "nearest-exact", scale_by = 2.0);
    n.SaveImage(images = up, filename_prefix = "comfyc_upscaled");
    up
}
`;

let wasm = null; // { exports, memory }
let schemaText = '';
let lastWorkflow = null;
let lastPrompt = null;
let lastGraphName = 'workflow';

async function initWasm() {
  const resp = await fetch('comfyc_wasm.wasm');
  if (!resp.ok) throw new Error('failed to load comfyc_wasm.wasm (HTTP ' + resp.status + ')');
  const bytes = await resp.arrayBuffer();
  const { instance } = await WebAssembly.instantiate(bytes, {});
  const memory = instance.exports.memory;
  if (!memory || !instance.exports.comfyc_compile) {
    throw new Error('unexpected wasm module exports');
  }
  wasm = { exports: instance.exports, memory };
  $('status').textContent = 'compiler ready (wasm)';
  $('compileBtn').disabled = false;
}

// Write bytes into wasm memory; returns [ptr, len].
function writeInput(bytes) {
  const ptr = wasm.exports.comfyc_alloc(bytes.length);
  new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
  return [ptr, bytes.length];
}

function compile(sourceText, schemaJson) {
  const [sp, sl] = writeInput(enc.encode(sourceText));
  const [kp, kl] = writeInput(enc.encode(schemaJson || ''));
  const nameBytes = enc.encode('main.chanpuru');
  const [np, nl] = writeInput(nameBytes);
  const outLenPtr = wasm.exports.comfyc_alloc(4);
  try {
    const outPtr = wasm.exports.comfyc_compile(sp, sl, kp, kl, np, nl, outLenPtr);
    const outLen = new DataView(wasm.memory.buffer).getUint32(outLenPtr, true);
    let text = '';
    try {
      text = dec.decode(new Uint8Array(wasm.memory.buffer, outPtr, outLen));
    } finally {
      wasm.exports.comfyc_free(outPtr, outLen);
    }
    return JSON.parse(text);
  } finally {
    wasm.exports.comfyc_free(sp, sl);
    wasm.exports.comfyc_free(kp, kl);
    wasm.exports.comfyc_free(np, nl);
    wasm.exports.comfyc_free(outLenPtr, 4);
  }
}

function renderDiagnostics(diags) {
  const host = $('diag');
  host.innerHTML = '';
  for (const d of diags || []) {
    const div = document.createElement('div');
    div.className = d.severity || '';
    div.textContent = `[${d.line}:${d.column}] ${d.code} (${d.severity}) ${d.message}`;
    host.appendChild(div);
  }
}

function setSchema(text, label) {
  schemaText = text || '';
  let count = '';
  try {
    const v = JSON.parse(schemaText);
    count = Object.keys(v).length + ' classes';
    if (v && typeof v === 'object' && v.object_info && typeof v.object_info === 'object') {
      schemaText = JSON.stringify(v.object_info);
      count = Object.keys(v.object_info).length + ' classes';
    }
  } catch (e) { /* leave; compiler will report invalid JSON */ }
  $('schemaInfo').textContent = schemaText
    ? 'schema: ' + (label || 'loaded') + (count ? ' (' + count + ')' : '')
    : 'schema: none';
}

function downloadText(filename, text) {
  const blob = new Blob([text], { type: 'application/json' });
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

async function runCompile() {
  if (!wasm) return;
  const result = compile($('source').value, schemaText);
  renderDiagnostics(result.diagnostics || []);
  if (!result.ok) {
    lastWorkflow = null; lastPrompt = null;
    $('out').value = '';
    $('downloadWorkflowBtn').disabled = true;
    $('downloadPromptBtn').disabled = true;
    $('copyBtn').disabled = true;
    $('status').innerHTML = '<span class="error">compile failed — see diagnostics</span>';
    return;
  }
  lastWorkflow = result.workflow;
  lastPrompt = result.prompt;
  lastGraphName = result.graphName || 'workflow';
  $('out').value = JSON.stringify(result.workflow, null, 2);
  $('downloadWorkflowBtn').disabled = false;
  $('downloadPromptBtn').disabled = false;
  $('copyBtn').disabled = false;
  $('status').innerHTML = '<span class="ok">compiled: ' + result.graphName + ' → workflow.json + prompt.json</span>';
}

document.addEventListener('DOMContentLoaded', () => {
  $('source').value = SAMPLE_SOURCE;
  $('compileBtn').disabled = true;
  $('compileBtn').addEventListener('click', () => {
    try { runCompile(); } catch (e) { $('status').textContent = 'error: ' + e.message; }
  });
  $('sampleBtn').addEventListener('click', () => { $('source').value = SAMPLE_SOURCE; });
  $('sourceFile').addEventListener('change', async (e) => {
    const f = e.target.files && e.target.files[0];
    if (f) $('source').value = await f.text();
  });
  $('schemaFile').addEventListener('change', async (e) => {
    const f = e.target.files && e.target.files[0];
    if (f) setSchema(await f.text(), f.name);
  });
  $('sampleSchemaBtn').addEventListener('click', async () => {
    try {
      const resp = await fetch('sample-schema.json');
      if (!resp.ok) throw new Error('HTTP ' + resp.status);
      setSchema(await resp.text(), 'sample-schema.json');
    } catch (e) {
      $('status').textContent = 'error: cannot load sample schema: ' + e.message;
    }
  });
  $('downloadWorkflowBtn').addEventListener('click', () => {
    if (lastWorkflow) downloadText(lastGraphName + '.workflow.json', JSON.stringify(lastWorkflow, null, 2) + '\n');
  });
  $('downloadPromptBtn').addEventListener('click', () => {
    if (lastPrompt) downloadText(lastGraphName + '.prompt.json', JSON.stringify(lastPrompt, null, 2) + '\n');
  });
  $('copyBtn').addEventListener('click', async () => {
    try { await navigator.clipboard.writeText($('out').value); $('status').textContent = 'copied workflow.json'; }
    catch (e) { $('status').textContent = 'error: clipboard unavailable: ' + e.message; }
  });
  initWasm().catch((e) => { $('status').textContent = 'error: ' + e.message; });
});
