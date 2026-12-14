import { useId, useState } from 'react';

import { OpenSelect } from '../OpenSelect';
import { showErrorToast } from '../desktop-toasts';
import { t } from '../i18n';
import { record } from '../record-utils';
import { useSection } from '../section-store';
import type { PanelContext, RecordValue } from './capability-data';
import {
  ExtensionAction,
  ExtensionItemList,
  ExtensionItemRow,
  ExtensionNote,
  ExtensionSection,
} from './extension-detail';

const PRESET_MODELS: Readonly<Record<string, readonly string[]>> = {
  openai: ['text-embedding-3-small', 'text-embedding-3-large', 'text-embedding-ada-002'],
  gemini: ['gemini-embedding-2', 'gemini-embedding-001'],
  openrouter: ['openai/text-embedding-3-small', 'openai/text-embedding-3-large', 'qwen/qwen3-embedding-8b'],
};

export function MemoryEmbeddingSetting({
  api,
  memory,
  providerSetup,
}: {
  api: PanelContext['api'];
  memory: RecordValue;
  providerSetup: unknown;
}) {
  const liveSetup = useSection<RecordValue>('providerSetup');
  const save = api.setMemoryEmbedding;
  if (!save) return null;
  const setup = record(liveSetup ?? providerSetup);
  const stored = record(memory.embeddingSelection);
  const selected =
    typeof stored.provider === 'string' && typeof stored.model === 'string'
      ? { provider: stored.provider, model: stored.model }
      : null;
  return (
    <EmbeddingForm
      key={JSON.stringify(selected)}
      save={save}
      selected={selected}
      info={record(memory.info)}
      providers={setup.managedByClient === true ? [] : setup.api}
    />
  );
}

type Selection = { provider: string; model: string };

function EmbeddingForm({
  save,
  selected,
  info,
  providers,
}: {
  save(selection: Selection | null): Promise<void>;
  selected: Selection | null;
  info: RecordValue;
  providers: unknown;
}) {
  const [provider, setProvider] = useState(selected?.provider ?? 'local');
  const [model, setModel] = useState(selected?.model ?? '');
  const [saving, setSaving] = useState(false);
  const modelsId = useId();
  const local = provider === 'local';
  const modelId = model.trim();
  const options = [{ value: 'local', label: t('On this device') }];
  if (Array.isArray(providers)) {
    for (const row of providers.map(record)) {
      if (typeof row.id !== 'string' || row.authenticated !== true || row.enabled === false) continue;
      const custom = row.id.startsWith('custom-') && ['openai-chat', 'openai-responses'].includes(String(row.protocol));
      if (!custom && !Object.hasOwn(PRESET_MODELS, row.id)) continue;
      options.push({ value: row.id, label: String(row.name || row.id) });
    }
  }
  if (selected && !options.some(({ value }) => value === selected.provider)) {
    options.push({ value: selected.provider, label: `${selected.provider} · ${t('Unavailable')}` });
  }
  const pendingRestart = selected
    ? info.provider !== selected.provider || info.model !== selected.model
    : info.device === 'remote';
  const unchanged = local ? !selected : provider === selected?.provider && modelId === selected?.model;
  const saveSelection = async () => {
    setSaving(true);
    try {
      await save(local ? null : { provider, model: modelId });
    } catch (error) {
      showErrorToast(t("Couldn't save the embedding model."), error instanceof Error ? error.message : String(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <ExtensionSection title={t('Semantic search')}>
      <ExtensionItemList>
        <ExtensionItemRow
          title={t('Provider')}
          control={
            <OpenSelect
              className="extensions-select"
              ariaLabel={t('Provider')}
              value={provider}
              disabled={saving}
              options={options}
              onChange={(value) => {
                setProvider(value);
                setModel(PRESET_MODELS[value]?.[0] ?? '');
              }}
            />
          }
        />
        {!local && (
          <ExtensionItemRow
            title={t('Embedding model')}
            control={
              <>
                <input
                  className="conn-input"
                  aria-label={t('Embedding model')}
                  list={modelsId}
                  placeholder={t('Model ID')}
                  value={model}
                  maxLength={256}
                  disabled={saving}
                  onChange={(event) => setModel(event.target.value)}
                />
                <datalist id={modelsId}>
                  {PRESET_MODELS[provider]?.map((id) => (
                    <option key={id} value={id} />
                  ))}
                </datalist>
              </>
            }
          />
        )}
      </ExtensionItemList>
      {!local && (
        <ExtensionNote>{t('Memory text and search queries will be sent to the selected provider.')}</ExtensionNote>
      )}
      {pendingRestart && (
        <ExtensionNote>
          {t('Restart Mixdog to apply the saved embedding model and rebuild the search index.')}
        </ExtensionNote>
      )}
      <ExtensionAction disabled={saving || unchanged || (!local && !modelId)} onClick={() => void saveSelection()}>
        {t('Save')}
      </ExtensionAction>
    </ExtensionSection>
  );
}
