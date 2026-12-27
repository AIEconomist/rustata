import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from "react";

import { AlertIcon, CheckIcon, ChevronIcon, StopIcon, TagIcon } from "../chrome/icons";
import { formatNumber } from "../data/format";
import type { MatrixValue, ReturnStore, ScalarValue } from "../protocol/types";
import { useStore, useWorkbench } from "../state/hooks";
import { INSPECTOR_TABS, TESTIDS, type InspectorTab } from "../testids";

interface InspectorMenuRequest {
  x: number;
  y: number;
  label: string;
  insertText: string;
}

const InspectorMenuContext = createContext<((req: InspectorMenuRequest) => void) | null>(null);

function useInsertActions(insertText: string, label = "Insert in Command") {
  const store = useStore();
  const openMenu = useContext(InspectorMenuContext);
  const insert = () => store.insertInConsole(insertText);
  const onContextMenu = (event: MouseEvent<HTMLElement>) => {
    if (!openMenu) return;
    event.preventDefault();
    openMenu({ x: event.clientX, y: event.clientY, label, insertText });
  };
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (!openMenu) return;
    if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
      event.preventDefault();
      const rect = event.currentTarget.getBoundingClientRect();
      openMenu({ x: rect.left + 12, y: rect.bottom + 2, label, insertText });
    }
  };
  return { insert, onContextMenu, onKeyDown };
}

function ScalarText({ value }: { value: ScalarValue }) {
  if (value === null) return <span className="rs-missing">.</span>;
  if (typeof value === "number") {
    return <span className="rs-num">{formatNumber(value, "%12.0g")}</span>;
  }
  if (typeof value === "string") return <span className="text-ink-2">"{value}"</span>;
  return (
    <span className="rs-missing" data-extended={value.missing !== "."}>
      {value.missing}
    </span>
  );
}

function Section({
  title,
  count,
  children,
}: {
  title: ReactNode;
  count?: number;
  children: ReactNode;
}) {
  return (
    <section className="border-b border-line">
      <h3 className="flex items-center gap-2 bg-sunken px-3 py-1 text-badge font-semibold text-ink-2">
        <span>{title}</span>
        {count !== undefined && <span className="rs-num font-normal text-ink-3">{count}</span>}
      </h3>
      {children}
    </section>
  );
}

function Empty({ children }: { children: ReactNode }) {
  return <p className="m-0 px-3 py-2 text-dense text-ink-3">{children}</p>;
}

/** A matrix as a grid with its row and column names. */
export function MatrixGrid({ name, matrix }: { name: string; matrix: MatrixValue }) {
  if (matrix.truncated || matrix.values === null) {
    return (
      <p className="m-0 px-3 py-2 text-dense text-ink-3">
        {matrix.rows} × {matrix.cols}: too large to show inline.
      </p>
    );
  }
  return (
    <div className="max-h-64 overflow-auto px-3 pb-2">
      <table
        data-testid={TESTIDS.matrixGrid}
        data-matrix={name}
        data-rows={matrix.rows}
        data-cols={matrix.cols}
        className="rs-mono border-collapse text-dense"
      >
        <thead>
          <tr>
            <th className="sticky left-0 bg-panel" />
            {matrix.col_names.map((column, index) => (
              <th
                key={`${index}:${column}`}
                scope="col"
                className="border-b border-line-strong px-2 py-0.5 text-right font-medium text-ink-2"
              >
                {column}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {matrix.values.map((row, rowIndex) => (
            <tr key={rowIndex}>
              <th
                scope="row"
                className="sticky left-0 border-r border-line-strong bg-panel px-2 py-0.5 text-left font-medium whitespace-nowrap text-ink-2"
              >
                {matrix.row_names[rowIndex] ?? `r${rowIndex + 1}`}
              </th>
              {row.map((cell, columnIndex) => (
                <td key={columnIndex} className="px-2 py-0.5 text-right whitespace-nowrap text-ink">
                  <ScalarText value={cell} />
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function MatrixRow({
  name,
  matrix,
  store,
  expanded,
  onToggle,
}: {
  name: string;
  matrix: MatrixValue;
  store: string;
  expanded: boolean;
  onToggle: () => void;
}) {
  const refText = store === "matrix" ? name : `${store}(${name})`;
  const { onContextMenu, onKeyDown } = useInsertActions(refText);
  return (
    <li>
      <button
        type="button"
        data-testid={TESTIDS.returnMatrix}
        data-store={store}
        data-name={name}
        aria-expanded={expanded}
        className="flex h-[26px] w-full items-center gap-1.5 px-3 text-left text-dense hover:bg-hover"
        onClick={onToggle}
        onContextMenu={onContextMenu}
        onKeyDown={onKeyDown}
      >
        <ChevronIcon direction={expanded ? "down" : "right"} size={12} className="text-ink-3" />
        <span className="rs-mono text-ink">
          {store}({name})
        </span>
        <span className="flex-1" />
        <span className="rs-badge">
          {matrix.rows} × {matrix.cols}
        </span>
      </button>
      {expanded && <MatrixGrid name={name} matrix={matrix} />}
    </li>
  );
}

function MatrixList({ matrices, store }: { matrices: Record<string, MatrixValue>; store: string }) {
  const [open, setOpen] = useState<string | null>(null);
  const names = Object.keys(matrices);
  if (names.length === 0) return null;
  return (
    <ul className="m-0 list-none p-0">
      {names.map((name) => {
        const matrix = matrices[name];
        const expanded = open === name;
        return (
          <MatrixRow
            key={name}
            name={name}
            matrix={matrix}
            store={store}
            expanded={expanded}
            onToggle={() => setOpen(expanded ? null : name)}
          />
        );
      })}
    </ul>
  );
}

function ReturnScalarRow({
  store,
  name,
  value,
}: {
  store: "r" | "e";
  name: string;
  value: ScalarValue;
}) {
  const refText = `${store}(${name})`;
  const { insert, onContextMenu, onKeyDown } = useInsertActions(refText);
  return (
    <div
      data-testid={TESTIDS.returnScalar}
      data-store={store}
      data-name={name}
      tabIndex={0}
      title={`Double-click to insert ${refText} in Command`}
      className="flex min-h-[26px] cursor-default items-center gap-3 px-3 text-dense hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      <dt className="rs-mono shrink-0 text-ink">{refText}</dt>
      <dd className="rs-mono m-0 min-w-0 flex-1 truncate text-right text-ink">
        <ScalarText value={value} />
      </dd>
    </div>
  );
}

function ReturnMacroRow({
  store,
  name,
  value,
}: {
  store: "r" | "e";
  name: string;
  value: string;
}) {
  const refText = `${store}(${name})`;
  const { insert, onContextMenu, onKeyDown } = useInsertActions(refText);
  return (
    <div
      data-testid={TESTIDS.returnMacro}
      data-store={store}
      data-name={name}
      tabIndex={0}
      title={`Double-click to insert ${refText} in Command`}
      className="flex min-h-[26px] cursor-default items-start gap-3 px-3 py-1 text-dense hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      <dt className="rs-mono shrink-0 text-ink">{refText}</dt>
      <dd
        className="rs-mono m-0 min-w-0 flex-1 text-right break-words text-ink-2"
        title={value}
      >
        {value.length > 120 ? `${value.slice(0, 120)}…` : value}
      </dd>
    </div>
  );
}

function ReturnList({ store, values }: { store: "r" | "e"; values: ReturnStore }) {
  const scalars = Object.entries(values.scalars);
  const macros = Object.entries(values.macros);
  const matrices = Object.keys(values.matrices).length;
  const total = scalars.length + macros.length + matrices;
  return (
    <Section title={<span className="rs-mono">{store}()</span>} count={total}>
      {total === 0 && (
        <Empty>
          {store === "r"
            ? "No r() results. Run a command such as summarize."
            : "No e() results. Run an estimation command."}
        </Empty>
      )}
      <dl className="m-0">
        {scalars.map(([name, value]) => (
          <ReturnScalarRow key={`s:${name}`} store={store} name={name} value={value} />
        ))}
        {macros.map(([name, value]) => (
          <ReturnMacroRow key={`m:${name}`} store={store} name={name} value={value} />
        ))}
      </dl>
      <MatrixList matrices={values.matrices} store={store} />
    </Section>
  );
}

function VariableRowItem({
  name,
  label,
  valueLabel,
  storageType,
}: {
  name: string;
  label: string | null;
  valueLabel: string | null;
  storageType: string;
}) {
  const { insert, onContextMenu, onKeyDown } = useInsertActions(name);
  return (
    <li
      data-testid={TESTIDS.variableRow}
      data-var={name}
      tabIndex={0}
      title={label ?? `Double-click to insert ${name} in Command`}
      className="flex min-h-[26px] cursor-default items-center gap-2 border-b border-line px-3 py-0.5 text-dense hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      <span className="rs-mono shrink-0 font-medium text-ink">{name}</span>
      {valueLabel && (
        <TagIcon size={11} className="shrink-0 text-accent" aria-label="has value labels" />
      )}
      <span className="min-w-0 flex-1 truncate text-ink-3">{label ?? ""}</span>
      <span className="rs-badge shrink-0">{storageType}</span>
    </li>
  );
}

function VariablesPanel() {
  // Not `meta`: it is new after every command, the list only when a command changed it.
  const all = useWorkbench((state) => state.meta?.variables);
  const [filter, setFilter] = useState("");
  const variables = useMemo(() => {
    if (!all) return [];
    const needle = filter.trim().toLowerCase();
    if (needle === "") return all;
    return all.filter(
      (variable) =>
        variable.name.toLowerCase().includes(needle) ||
        (variable.label ?? "").toLowerCase().includes(needle),
    );
  }, [all, filter]);

  if (!all || all.length === 0) return <Empty>No variables: there is no data in memory.</Empty>;
  return (
    <>
      <div className="sticky top-0 z-10 border-b border-line bg-panel p-2">
        <label htmlFor="rs-variable-filter" className="sr-only">
          Filter variables
        </label>
        <input
          id="rs-variable-filter"
          data-testid={TESTIDS.variableFilter}
          className="rs-input h-7 w-full text-dense"
          placeholder={`Filter ${all.length.toLocaleString("en-US")} variables`}
          value={filter}
          onChange={(event) => setFilter(event.target.value)}
        />
      </div>
      <ul className="m-0 list-none p-0">
        {variables.slice(0, 2000).map((variable) => (
          <VariableRowItem
            key={variable.name}
            name={variable.name}
            label={variable.label}
            valueLabel={variable.value_label}
            storageType={variable.storage_type}
          />
        ))}
      </ul>
      {variables.length === 0 && <Empty>No variable matches “{filter}”.</Empty>}
      {variables.length > 2000 && (
        <Empty>Showing the first 2,000 matches. Narrow the filter to see the rest.</Empty>
      )}
    </>
  );
}

function ReturnsPanel() {
  const inspect = useWorkbench((state) => state.inspect);
  if (!inspect) return <Empty>Not connected.</Empty>;
  return (
    <>
      <ReturnList store="r" values={inspect.r} />
      <ReturnList store="e" values={inspect.e} />
    </>
  );
}

function GlobalMacroRow({ name, value }: { name: string; value: string }) {
  const refText = `$${name}`;
  const { insert, onContextMenu, onKeyDown } = useInsertActions(refText);
  return (
    <div
      data-testid={TESTIDS.globalMacro}
      data-name={name}
      tabIndex={0}
      title={`Double-click to insert ${refText} in Command`}
      className="flex min-h-[26px] cursor-default items-start gap-3 px-3 py-1 text-dense hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      <dt className="rs-mono shrink-0 text-ink">{refText}</dt>
      <dd className="rs-mono m-0 min-w-0 flex-1 text-right break-words text-ink-2">{value}</dd>
    </div>
  );
}

function LocalMacroRow({ name }: { name: string }) {
  const refText = `\`${name}'`;
  const { insert, onContextMenu, onKeyDown } = useInsertActions(refText);
  return (
    <li
      data-testid={TESTIDS.localMacro}
      data-name={name}
      tabIndex={0}
      title={`Double-click or press Enter to insert ${refText} in Command`}
      className="rs-mono flex h-[26px] cursor-default items-center px-3 text-dense text-ink hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={(event) => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          insert();
          return;
        }
        onKeyDown(event);
      }}
    >
      {refText}
    </li>
  );
}

function UserScalarRow({ name, value }: { name: string; value: ScalarValue }) {
  const { insert, onContextMenu, onKeyDown } = useInsertActions(name);
  return (
    <div
      data-testid={TESTIDS.returnScalar}
      data-store="scalar"
      data-name={name}
      tabIndex={0}
      title={`Double-click to insert ${name} in Command`}
      className="flex min-h-[26px] cursor-default items-center gap-3 px-3 text-dense hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      <dt className="rs-mono shrink-0 text-ink">{name}</dt>
      <dd className="rs-mono m-0 min-w-0 flex-1 truncate text-right text-ink">
        <ScalarText value={value} />
      </dd>
    </div>
  );
}

function MacrosPanel() {
  const inspect = useWorkbench((state) => state.inspect);
  if (!inspect) return <Empty>Not connected.</Empty>;
  const globals = Object.entries(inspect.globals);
  const locals = inspect.local_names ?? [];
  const scalars = Object.entries(inspect.scalars);
  const matrices = Object.keys(inspect.matrices).length;
  return (
    <>
      <Section title="Globals" count={globals.length}>
        {globals.length === 0 && <Empty>No global macros are defined.</Empty>}
        <dl className="m-0">
          {globals.map(([name, value]) => (
            <GlobalMacroRow key={name} name={name} value={value} />
          ))}
        </dl>
      </Section>
      <Section title="Locals" count={locals.length}>
        {locals.length === 0 ? (
          <Empty>
            No local macros in the current interactive frame. Locals defined inside a saved do-file
            or program end when it finishes.
          </Empty>
        ) : (
          <ul className="m-0 list-none p-0">
            {locals.map((name) => (
              <LocalMacroRow key={name} name={name} />
            ))}
          </ul>
        )}
      </Section>
      <Section title="Scalars" count={scalars.length}>
        {scalars.length === 0 && <Empty>No scalars are defined.</Empty>}
        <dl className="m-0">
          {scalars.map(([name, value]) => (
            <UserScalarRow key={name} name={name} value={value} />
          ))}
        </dl>
      </Section>
      <Section title="Matrices" count={matrices}>
        {matrices === 0 && <Empty>No matrices are defined.</Empty>}
        <MatrixList matrices={inspect.matrices} store="matrix" />
      </Section>
    </>
  );
}

function StoredModelRow({ name }: { name: string }) {
  const { insert, onContextMenu, onKeyDown } = useInsertActions(name);
  return (
    <li
      data-testid={TESTIDS.storedModel}
      data-name={name}
      tabIndex={0}
      title={`Double-click to insert ${name} in Command`}
      className="rs-mono flex h-[26px] cursor-default items-center px-3 text-dense text-ink hover:bg-hover"
      onDoubleClick={insert}
      onContextMenu={onContextMenu}
      onKeyDown={onKeyDown}
    >
      {name}
    </li>
  );
}

function ModelsPanel() {
  const inspect = useWorkbench((state) => state.inspect);
  if (!inspect) return <Empty>Not connected.</Empty>;
  const active = inspect.e.macros.cmd;
  return (
    <>
      <Section title="Active estimates">
        {active ? (
          <dl className="m-0 px-3 py-2 text-dense">
            <div className="flex gap-3">
              <dt className="w-24 shrink-0 text-ink-3">Command</dt>
              <dd className="rs-mono m-0 min-w-0 flex-1 break-words text-ink">
                {inspect.e.macros.cmdline ?? active}
              </dd>
            </div>
            {inspect.e.macros.depvar && (
              <div className="mt-1 flex gap-3">
                <dt className="w-24 shrink-0 text-ink-3">Dep. variable</dt>
                <dd className="rs-mono m-0 text-ink">{inspect.e.macros.depvar}</dd>
              </div>
            )}
            {"N" in inspect.e.scalars && (
              <div className="mt-1 flex gap-3">
                <dt className="w-24 shrink-0 text-ink-3">Observations</dt>
                <dd className="rs-mono m-0 text-ink">
                  <ScalarText value={inspect.e.scalars.N} />
                </dd>
              </div>
            )}
          </dl>
        ) : (
          <Empty>No estimation results in memory.</Empty>
        )}
      </Section>
      <Section title="Stored models" count={inspect.stored_estimates.length}>
        {inspect.stored_estimates.length === 0 && (
          <Empty>
            Nothing stored. Keep a model with{" "}
            <span className="rs-mono">estimates store name</span>.
          </Empty>
        )}
        <ul className="m-0 list-none p-0">
          {inspect.stored_estimates.map((name) => (
            <StoredModelRow key={name} name={name} />
          ))}
        </ul>
      </Section>
    </>
  );
}

function HistoryRowItem({
  code,
  status,
  rc,
}: {
  code: string;
  status: "running" | "ok" | "error" | "cancelled";
  rc: number | null;
}) {
  const store = useStore();
  const { onContextMenu, onKeyDown } = useInsertActions(
    code,
    code.includes("\n") ? "Insert full command" : "Insert in Command",
  );
  return (
    <li className="border-b border-line">
      <button
        type="button"
        data-testid={TESTIDS.historyItem}
        data-status={status}
        data-rc={rc ?? ""}
        title="Put this command on the command line"
        className="flex min-h-[26px] w-full items-start gap-2 px-3 py-1 text-left text-dense hover:bg-hover"
        onClick={() => store.setConsoleDraft(code)}
        onContextMenu={onContextMenu}
        onKeyDown={onKeyDown}
      >
        <span
          className={`mt-0.5 shrink-0 ${
            status === "error"
              ? "text-danger"
              : status === "cancelled"
                ? "text-ink-3"
                : "text-ok"
          }`}
        >
          {status === "error" ? (
            <AlertIcon size={12} />
          ) : status === "cancelled" ? (
            <StopIcon size={12} />
          ) : (
            <CheckIcon size={12} />
          )}
        </span>
        <span className="rs-mono min-w-0 flex-1 truncate text-ink">{code.split("\n")[0]}</span>
        {code.includes("\n") && (
          <span className="rs-badge shrink-0">{code.split("\n").length} lines</span>
        )}
        {status !== "ok" && rc !== null && (
          <span className="rs-mono shrink-0 text-ink-3">r({rc})</span>
        )}
      </button>
    </li>
  );
}

function HistoryPanel() {
  const history = useWorkbench((state) => state.history);
  if (history.length === 0) return <Empty>Commands you run are listed here.</Empty>;
  return (
    <ol className="m-0 list-none p-0">
      {[...history].reverse().map((item) => (
        <HistoryRowItem key={item.key} code={item.code} status={item.status} rc={item.rc} />
      ))}
    </ol>
  );
}

const PANELS: Record<InspectorTab, () => ReactNode> = {
  variables: () => <VariablesPanel />,
  returns: () => <ReturnsPanel />,
  macros: () => <MacrosPanel />,
  models: () => <ModelsPanel />,
  history: () => <HistoryPanel />,
};

/** The state inspector: variables, r()/e() results, macros, stored models, command history. */
export function Inspector() {
  const store = useStore();
  const tab = useWorkbench((state) => state.inspectorTab);
  const [menu, setMenu] = useState<InspectorMenuRequest | null>(null);

  const openMenu = useCallback((req: InspectorMenuRequest) => {
    setMenu(req);
  }, []);

  useEffect(() => {
    if (!menu) return;
    const close = () => setMenu(null);
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") setMenu(null);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", onKey);
    };
  }, [menu]);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const index = INSPECTOR_TABS.findIndex((item) => item.id === tab);
    let next = index;
    if (event.key === "ArrowRight") next = (index + 1) % INSPECTOR_TABS.length;
    else if (event.key === "ArrowLeft") next = (index + INSPECTOR_TABS.length - 1) % INSPECTOR_TABS.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = INSPECTOR_TABS.length - 1;
    else return;
    event.preventDefault();
    store.setInspectorTab(INSPECTOR_TABS[next].id);
    document.getElementById(`rs-tab-${INSPECTOR_TABS[next].id}`)?.focus();
  };

  return (
    <InspectorMenuContext.Provider value={openMenu}>
      <aside
        data-testid={TESTIDS.inspector}
        aria-label="State inspector"
        className="flex h-full min-h-0 flex-col bg-panel"
      >
        <div
          role="tablist"
          aria-label="Session state"
          onKeyDown={onKeyDown}
          className="rs-tabs-fit flex shrink-0 overflow-x-auto border-b border-line bg-sunken"
        >
          {INSPECTOR_TABS.map((item) => (
            <button
              key={item.id}
              type="button"
              role="tab"
              id={`rs-tab-${item.id}`}
              data-testid={item.testid}
              aria-selected={tab === item.id}
              aria-controls="rs-inspector-panel"
              tabIndex={tab === item.id ? 0 : -1}
              title={item.label}
              className="rs-tab"
              onClick={() => store.setInspectorTab(item.id)}
            >
              {item.label}
            </button>
          ))}
        </div>
        {/* `contain-paint`: with thousands of variables listed here, typing elsewhere must not make
            the browser walk every row. Menus belong outside this box: it would clip them. */}
        <div
          role="tabpanel"
          id="rs-inspector-panel"
          aria-labelledby={`rs-tab-${tab}`}
          data-testid={TESTIDS.inspectorPanel}
          data-tab={tab}
          tabIndex={0}
          className="min-h-0 flex-1 overflow-y-auto contain-paint"
        >
          {PANELS[tab]()}
        </div>
        {menu && (
          <div
            role="menu"
            aria-label="Inspector actions"
            className="rs-popover fixed z-50 min-w-[168px] py-1"
            style={{
              left: Math.max(8, Math.min(menu.x, (typeof window !== "undefined" ? window.innerWidth : 1200) - 184)),
              top: Math.max(8, Math.min(menu.y, (typeof window !== "undefined" ? window.innerHeight : 800) - 48)),
            }}
            onMouseDown={(event) => event.stopPropagation()}
          >
            <button
              type="button"
              role="menuitem"
              autoFocus
              className="rs-menu-item"
              onClick={() => {
                store.insertInConsole(menu.insertText);
                setMenu(null);
              }}
            >
              <span>{menu.label}</span>
            </button>
          </div>
        )}
      </aside>
    </InspectorMenuContext.Provider>
  );
}
