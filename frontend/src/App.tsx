import { createSignal, onSettled, Show } from "solid-js";
import { loadIdentity } from "./api";
import { JoinGate } from "./pages/JoinGate";
import { Lobby } from "./pages/Lobby";
import { TablePage } from "./pages/TablePage";
import { TABLE_CODE_PATTERN } from "./utils/table";

const TABLE_PATH = new RegExp(`^/table/(${TABLE_CODE_PATTERN})/?$`);

export function App() {
  const [path, setPath] = createSignal(location.pathname);

  const go = (to: string) => {
    history.pushState(null, "", to);
    setPath(to);
  };

  onSettled(() => {
    const onPop = () => setPath(location.pathname);
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  });

  const tableCode = () => path().match(TABLE_PATH)?.[1] ?? null;
  // Invite links open a table directly, so ask for a name first if the lobby never did.
  // Re-read on every navigation (the lobby saves the name as it is typed) and once the gate saves one.
  const [nameSaved, setNameSaved] = createSignal(0);
  const named = () => (path(), nameSaved(), loadIdentity().name.trim() !== "");

  return (
    <Show when={tableCode()} keyed fallback={<Lobby navigate={go} />}>
      {code => (
        <Show when={named()} fallback={<JoinGate code={code} onReady={() => setNameSaved(n => n + 1)} navigate={go} />}>
          <TablePage code={code} navigate={go} />
        </Show>
      )}
    </Show>
  );
}
