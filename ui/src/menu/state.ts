/** What the native menu needs to know about the workbench (`rustata_menu_state`). */

import type { ThemeChoice } from "../lib/browser";
import type { MenuState } from "../protocol/transport";
import type { WorkbenchState } from "../state/store";

/**
 * The menu state `state` and the theme choice imply. Each field mirrors the control the
 * workbench itself enables or checks for the same thing (Save, Run file, the e(sample) toggle).
 */
export function menuStateOf(state: WorkbenchState, theme: ThemeChoice): MenuState {
  const { doc } = state;
  const unsaved = doc.text !== doc.savedText;
  return {
    connected: state.connection.state === "connected",
    running: state.running !== null,
    canSave: doc.path === null || unsaved,
    unsaved,
    dataChanged: state.meta?.changed ?? false,
    docEmpty: doc.text.trim() === "",
    // `e(cmd)` is what `estimation.export` builds its table from.
    hasEstimates: (state.inspect?.e.macros.cmd ?? "") !== "",
    hasEsample: state.meta?.has_esample ?? false,
    valueLabels: state.valueLabels,
    esampleHighlight: state.esampleHighlight,
    theme,
  };
}
