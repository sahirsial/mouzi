// AI renaming settings (Ollama, local only) — Intel Mac fork.
// Mounted in the Review Queue, where Prompt-mode suggestions are approved.
// Labels are plain English for now; i18n keys are a follow-up (see
// docs/INTEL-MAC-OLLAMA.md).
import { useEffect, useState } from 'react';
import { useAppStore, defaultAiSettings, AiSettings as AiSettingsType, AiStatus } from '../store/useAppStore';
import { buttonClass, primaryClass } from './BetaControls';

const inputClass = 'w-full rounded border border-border bg-transparent px-2 py-1 text-sm';

export default function AiSettings() {
  const { aiSettings, loadAiSettings, saveAiSettings, getAiStatus } = useAppStore();
  const [draft, setDraft] = useState<AiSettingsType>(defaultAiSettings);
  const [status, setStatus] = useState<AiStatus | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState('');

  useEffect(() => { void loadAiSettings(); }, []);
  useEffect(() => { if (aiSettings) setDraft(aiSettings); }, [aiSettings]);

  async function refreshStatus() {
    try { setStatus(await getAiStatus()); } catch { setStatus(null); }
  }
  useEffect(() => { void refreshStatus(); }, []);

  async function save() {
    setBusy(true); setMessage('');
    try {
      await saveAiSettings(draft);
      setMessage('Saved.');
      await refreshStatus();
    } catch (e) {
      setMessage(`Could not save: ${String(e)}`);
    } finally { setBusy(false); }
  }

  const set = (patch: Partial<AiSettingsType>) => setDraft(d => ({ ...d, ...patch }));

  return <section className="rounded-lg border border-border p-3 space-y-3" aria-label="AI renaming">
    <h3 className="text-base font-semibold">AI renaming (Ollama, local only)</h3>
    <p className="text-sm text-text-muted">
      Mouzi asks your local Ollama for a content-based name for files with junk names
      (IMG_…, Screenshot …, document (3), …). Nothing leaves your Mac. Files you
      named yourself are never renamed.
    </p>

    <div className="space-y-1 text-sm" role="radiogroup" aria-label="AI rename mode">
      <label className="flex gap-2 items-start">
        <input type="radio" className="mt-1" name="ai-mode" checked={draft.mode === 'prompt'} onChange={() => set({ mode: 'prompt' })} />
        <span><span className="font-medium">Prompt (default)</span> — suggest the name in the Review Queue; you approve it before anything moves.</span>
      </label>
      <label className="flex gap-2 items-start">
        <input type="radio" className="mt-1" name="ai-mode" checked={draft.mode === 'auto'} onChange={() => set({ mode: 'auto' })} />
        <span><span className="font-medium">Auto</span> — rename immediately in silent folders when Ollama is confident. Every rename is logged to History and can be undone.</span>
      </label>
      <label className="flex gap-2 items-start">
        <input type="radio" className="mt-1" name="ai-mode" checked={draft.mode === 'off'} onChange={() => set({ mode: 'off' })} />
        <span><span className="font-medium">Off</span> — AI renaming disabled; Mouzi behaves exactly as before.</span>
      </label>
    </div>

    <div className="grid gap-2 sm:grid-cols-2">
      <label className="text-sm space-y-1 block">
        <span className="block font-medium">Ollama URL</span>
        <input className={inputClass} value={draft.ollama_url} onChange={e => set({ ollama_url: e.target.value })} placeholder="http://localhost:11434" />
      </label>
      <label className="text-sm space-y-1 block">
        <span className="block font-medium">Timeout (seconds)</span>
        <input className={inputClass} type="number" min={5} max={300} value={draft.timeout_seconds} onChange={e => set({ timeout_seconds: Number(e.target.value) || 60 })} />
      </label>
      <label className="text-sm space-y-1 block">
        <span className="block font-medium">Vision model (images, screenshots)</span>
        <input className={inputClass} value={draft.vision_model} onChange={e => set({ vision_model: e.target.value })} placeholder="qwen3-vl:8b" />
      </label>
      <label className="text-sm space-y-1 block">
        <span className="block font-medium">Text model (PDFs, text files)</span>
        <input className={inputClass} value={draft.text_model} onChange={e => set({ text_model: e.target.value })} placeholder="qwen2.5:3b" />
      </label>
    </div>

    <div className="flex flex-wrap items-center gap-2">
      <button className={primaryClass} disabled={busy} onClick={save}>Save AI settings</button>
      <button className={buttonClass} disabled={busy} onClick={refreshStatus}>Check Ollama</button>
      {message && <span className="text-sm" role="status">{message}</span>}
    </div>

    {status && <p className="text-sm text-text-muted" role="status">
      {status.reachable
        ? <>Ollama reachable at {status.ollama_url}. Models: {status.models.length ? status.models.join(', ') : 'none listed — pull qwen3-vl:8b, qwen2.5:3b and moondream:latest (see docs/INTEL-MAC-OLLAMA.md).'}</>
        : <>Ollama not reachable at {status.ollama_url}. Start it with <code>ollama serve</code> — AI renaming falls back to the normal rules until then.</>}
    </p>}
  </section>;
}
