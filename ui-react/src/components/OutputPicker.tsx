import type { DeviceList, Settings } from "../engine";

interface Props {
  devices: DeviceList;
  settings: Settings;
  onChange: (settings: Settings) => void;
  onRefresh: () => void;
}

const DEFAULT = "";

/** Choix des deux sorties du moteur : le casque (pour toi) et le câble (pour Discord). */
export function OutputPicker({ devices, settings, onChange, onRefresh }: Props) {
  const outputs = devices.outputs;
  // Une sortie choisie mais débranchée reste visible, marquée « absente ».
  const withSaved = (saved: string | null) => (saved && !outputs.includes(saved) ? [...outputs, saved] : outputs);
  const label = (name: string) => (outputs.includes(name) ? name : `${name} (absente)`);

  return (
    <section className="outputs" aria-label="Sortie audio">
      <h2>Sortie audio</h2>
      <label>
        <span>Dans ton casque</span>
        <select
          value={settings.monitor_device ?? DEFAULT}
          onChange={(e) => onChange({ ...settings, monitor_device: e.target.value || null })}
        >
          <option value={DEFAULT}>
            Sortie par défaut de Windows{devices.default_output ? ` (${devices.default_output})` : ""}
          </option>
          {withSaved(settings.monitor_device).map((o) => (
            <option key={o} value={o}>
              {label(o)}
            </option>
          ))}
        </select>
      </label>
      <label>
        <span>Vers Discord</span>
        <select
          value={settings.virtual_device ?? DEFAULT}
          onChange={(e) => onChange({ ...settings, virtual_device: e.target.value || null })}
        >
          <option value={DEFAULT}>Aucune (seulement dans ton casque)</option>
          {withSaved(settings.virtual_device).map((o) => (
            <option key={o} value={o}>
              {label(o)}
              {o === devices.vb_cable ? " · câble virtuel" : ""}
            </option>
          ))}
        </select>
      </label>
      {!devices.vb_cable && <p className="hint">VB-Cable n'est pas installé : Discord n'entendra pas les sons.</p>}
      <button className="ghost" onClick={onRefresh}>
        Relire les sorties
      </button>
    </section>
  );
}
