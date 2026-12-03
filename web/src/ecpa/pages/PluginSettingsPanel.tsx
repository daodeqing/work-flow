import { Notice } from '../components/Notice';
import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useI18n } from '../i18n';
import { pluginText } from '../i18n/plugins';
import { isRecord } from '../services/managementApi';
import { safePluginWebURL } from '../services/pluginResources';
import { pluginsApi, type PluginSettings } from '../services/plugins';
import { ECPA_REGISTRY_URL } from '../services/ecpaPlugins';

type SettingsField = 'directory' | 'sources' | 'auth';

export function PluginSettingsPanel({ onSaved, globalControl }: { onSaved: () => void; globalControl: ReactNode }) {
  const { t, locale } = useI18n();
  const pt = (key: Parameters<typeof pluginText>[0]) => pluginText(key, locale);
  const [original, setOriginal] = useState<PluginSettings | null>(null);
  const [directory, setDirectory] = useState('');
  const [sources, setSources] = useState('');
  const [auth, setAuth] = useState('[]');
  const [error, setError] = useState('');
  const [invalidFields, setInvalidFields] = useState<SettingsField[]>([]);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const pending = useRef(false);
  const generation = useRef(0);
  const errorId = useId();
  const directoryRef = useRef<HTMLInputElement>(null);
  const sourcesRef = useRef<HTMLTextAreaElement>(null);
  const authRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    const current = ++generation.current;
    setError('');
    void pluginsApi.getSettings().then(data => {
      if (generation.current !== current) return;
      setOriginal(data); setDirectory(data.dir); setSources(data.storeSources.join('\n')); setAuth(JSON.stringify(data.storeAuth, null, 2));
    }).catch(e => { if (generation.current === current) setError(String(e)); });
    return () => { ++generation.current; };
  }, [attempt]);
  const save = async () => {
    if (pending.current || !original) return;
    setError('');
    const list = sources.split('\n').map(value => value.trim()).filter(Boolean);
    let settingsAuth: unknown;
    try { settingsAuth = JSON.parse(auth); } catch { settingsAuth = null; }
    const invalid: SettingsField[] = [];
    if (!directory.trim()) invalid.push('directory');
    if (list.some(url => !safePluginWebURL(url))) invalid.push('sources');
    const rules = Array.isArray(settingsAuth) && settingsAuth.every(isRecord) ? settingsAuth : null;
    if (!rules) invalid.push('auth');
    setInvalidFields(invalid);
    if (invalid.length || !rules) {
      const refs = { directory: directoryRef, sources: sourcesRef, auth: authRef };
      refs[invalid[0]]?.current?.focus();
      return;
    }
    const changes: Partial<PluginSettings> = {};
    if (directory.trim() !== original.dir) changes.dir = directory.trim();
    if (JSON.stringify(list) !== JSON.stringify(original.storeSources)) changes.storeSources = list;
    if (JSON.stringify(rules) !== JSON.stringify(original.storeAuth)) changes.storeAuth = rules;
    pending.current = true; setBusy(true);
    const current = generation.current;
    try {
      if (Object.keys(changes).length) await pluginsApi.updateSettings(changes);
      if (current !== generation.current) return;
      setOriginal({ ...original, ...changes }); onSaved();
    } catch (e) { if (current === generation.current) setError(String(e)); }
    finally { pending.current = false; if (current === generation.current) setBusy(false); }
  };
  const fieldState = (field: SettingsField) => invalidFields.includes(field)
    ? { 'aria-invalid': true, 'aria-describedby': errorId }
    : {};
  const clearInvalid = (field: SettingsField) => {
    setInvalidFields(fields => fields.filter(item => item !== field));
  };
  return <form className="plugin-settings" aria-busy={busy || undefined} onSubmit={e => { e.preventDefault(); void save(); }}>
    {error && <Notice tone="error" variant="text">{error}</Notice>}
    {invalidFields.length > 0 && <p id={errorId} role="alert" className="plugin-settings-validation">{pt('invalidSettings')}</p>}
    {!original ? (error ? <button className="secondary-button" type="button" onClick={() => setAttempt(n => n + 1)}>{pt('retry')}</button> : <p className="plugin-loading" role="status">{t('common.loading')}</p>) : <>
      <fieldset className="surface-card plugin-settings-card" disabled={busy}>
        <legend>{pt('storageSettings')}</legend>
        <div className="plugin-settings-columns plugin-settings-basics">{globalControl}
        <label className="plugin-field">{pt('directory')}<input ref={directoryRef} {...fieldState('directory')} value={directory} onChange={e => { setDirectory(e.target.value); clearInvalid('directory'); }} /></label></div>
      </fieldset>
      <fieldset className="surface-card plugin-settings-card" disabled={busy}>
        <legend>{pt('registrySettings')}</legend>
        <div className="plugin-settings-columns">
        <label className="plugin-field">{pt('sources')}<textarea ref={sourcesRef} {...fieldState('sources')} rows={5} value={sources} onChange={e => { setSources(e.target.value); clearInvalid('sources'); }} spellCheck={false} /><small>{t('ecpaPlugins.sourceAutoHint')} <code>{ECPA_REGISTRY_URL}</code></small></label>
        <label className="plugin-field">{pt('auth')}<textarea ref={authRef} {...fieldState('auth')} rows={5} value={auth} onChange={e => { setAuth(e.target.value); clearInvalid('auth'); }} spellCheck={false} /></label>
        </div>
      </fieldset>
      <div className="plugin-settings-actions"><button className="primary-button" type="submit" disabled={busy} aria-busy={busy || undefined}>{busy ? t('common.loading') : t('common.save')}</button></div>
    </>}
  </form>;
}
