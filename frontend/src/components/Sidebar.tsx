import { createEffect, createSignal, For, Show } from "solid-js";
import type { ChatMessage } from "../types";
import { BTN_SMALL, INPUT, PANEL } from "../ui";
import { sameEntries } from "../utils/list";

interface SidebarProps {
  log: string[];
  chat: ChatMessage[];
  viewers: number;
  /** Returns false when the message couldn't be sent, so the draft is kept. */
  onChat: (text: string) => boolean;
  /** Set while the connection is down. */
  disabled?: boolean;
}

type Tab = "chat" | "history";

const HEADING = "mb-3 flex flex-wrap items-baseline justify-between gap-2 text-[10px] text-ink [text-shadow:none] max-lg:hidden";
const SCROLL = "flex h-[200px] flex-col gap-1 overflow-y-auto pr-1 text-xl max-lg:h-[180px] lg:h-auto lg:min-h-0 lg:flex-auto";
const TAB =
  "flex-1 cursor-pointer border-[3px] border-b-0 border-wood px-2 py-1 text-xl aria-selected:bg-parchment aria-selected:text-ink";

/**
 * Hand history and chat. Desktop shows both panels side by side in the column;
 * below `lg` (where the sidebar stacks under the table) they share one tabbed panel.
 */
/** Within a line or so of the end counts as reading the newest entries. */
function nearBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight < 32;
}

export function Sidebar(props: SidebarProps) {
  const [draft, setDraft] = createSignal("");
  const [tab, setTab] = createSignal<Tab>("chat");
  let logEl: HTMLDivElement | undefined;
  let chatEl: HTMLDivElement | undefined;

  // Whether each list was at its newest entry before the latest update. Kept from scroll
  // events, because by the time an effect runs the new entries have already grown the list.
  let followLog = true;
  let followChat = true;
  const onScroll = (event: Event) => {
    const el = event.currentTarget as HTMLDivElement;
    // A list hidden behind the other tab reports zero size; leave its state alone.
    if (el.clientHeight === 0) return;
    const atEnd = nearBottom(el);
    if (el === logEl) followLog = atEnd;
    else followChat = atEnd;
  };

  // Scroll to the newest entry when a list's contents change, unless the player has
  // scrolled up to read. Length alone stops changing once the server caps the list,
  // and every state message is a fresh array.
  let shownLog: string[] = [];
  let shownChat: ChatMessage[] = [];
  createEffect(
    () => props.log,
    log => {
      if (sameEntries(log, shownLog)) return;
      shownLog = log;
      if (logEl && followLog) logEl.scrollTop = logEl.scrollHeight;
    },
  );
  createEffect(
    () => props.chat,
    chat => {
      if (sameEntries(chat, shownChat, (a, b) => a.id === b.id)) return;
      shownChat = chat;
      if (chatEl && followChat) chatEl.scrollTop = chatEl.scrollHeight;
    },
  );
  // A list hidden behind the other tab can't scroll, so jump to its end when it is shown.
  createEffect(tab, current => {
    const el = current === "chat" ? chatEl : logEl;
    if (current === "chat") followChat = true;
    else followLog = true;
    if (el) el.scrollTop = el.scrollHeight;
  });

  // Tabs pattern: Left/Right (and Home/End) switch tabs and move focus; only the active tab is a tab stop.
  const onTabKey = (event: KeyboardEvent) => {
    if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const next: Tab = event.key === "Home" ? "chat" : event.key === "End" ? "history" : tab() === "chat" ? "history" : "chat";
    setTab(next);
    document.getElementById(`tab-${next}`)?.focus();
  };

  const submit = (event: SubmitEvent) => {
    event.preventDefault();
    const text = draft().trim();
    if (!text || !props.onChat(text)) return;
    setDraft("");
    // Show the player their own message when it comes back.
    followChat = true;
  };

  return (
    <aside class="flex min-h-0 flex-col gap-4 max-lg:gap-0 lg:h-full lg:gap-2.5">
      <div role="tablist" aria-label="Table panels" class="flex gap-1.5 lg:hidden" onKeyDown={onTabKey}>
        <button
          type="button"
          role="tab"
          id="tab-chat"
          aria-controls="panel-chat"
          aria-selected={tab() === "chat" ? "true" : "false"}
          tabindex={tab() === "chat" ? 0 : -1}
          class={`${TAB} bg-parchment-dark text-[#6b5232]`}
          onClick={() => setTab("chat")}
        >
          Chat · {props.viewers} watching
        </button>
        <button
          type="button"
          role="tab"
          id="tab-history"
          aria-controls="panel-history"
          aria-selected={tab() === "history" ? "true" : "false"}
          tabindex={tab() === "history" ? 0 : -1}
          class={`${TAB} bg-parchment-dark text-[#6b5232]`}
          onClick={() => setTab("history")}
        >
          Hand history
        </button>
      </div>

      <section
        id="panel-history"
        role="tabpanel"
        aria-labelledby="tab-history"
        class={[
          `${PANEL} flex min-h-0 flex-col lg:flex-1 lg:basis-0 lg:px-3.5 lg:py-2.5`,
          { "max-lg:hidden": tab() !== "history" },
        ]}
      >
        <h3 class={HEADING}>Hand history</h3>
        <div class={SCROLL} ref={el => (logEl = el)} onScroll={onScroll}>
          <For each={props.log}>{line => <div class="text-[#5a4426]">{line}</div>}</For>
        </div>
      </section>

      <section
        id="panel-chat"
        role="tabpanel"
        aria-labelledby="tab-chat"
        class={[
          `${PANEL} flex min-h-0 flex-col lg:flex-1 lg:basis-0 lg:px-3.5 lg:py-2.5`,
          { "max-lg:hidden": tab() !== "chat" },
        ]}
      >
        <h3 class={HEADING}>
          Table chat <span class="text-xl text-[#7a6442]">{props.viewers} watching</span>
        </h3>
        <div class={SCROLL} ref={el => (chatEl = el)} onScroll={onScroll}>
          {/* Keyed by the server's message id: every state message brings new objects, and
              once the oldest messages are dropped the rest shift up, so a row must follow its
              own message to keep its node (and any text selected in it). */}
          <For each={props.chat} keyed={msg => msg.id}>
            {msg => (
              <div class="text-ink">
                <strong class="font-normal text-red">{msg().name}</strong>
                <Show when={msg().spectator}>
                  {" "}
                  <span class="text-[#7a6442]">(watching)</span>
                </Show>{" "}
                {msg().text}
              </div>
            )}
          </For>
        </div>
        <form class="mt-2.5 flex gap-2" onSubmit={submit}>
          <input
            class={`${INPUT} flex-1 text-[22px]`}
            placeholder="Say something…"
            maxlength={300}
            value={draft()}
            onInput={e => setDraft(e.currentTarget.value)}
          />
          <button class={BTN_SMALL} type="submit" disabled={props.disabled}>
            Send
          </button>
        </form>
      </section>
    </aside>
  );
}
