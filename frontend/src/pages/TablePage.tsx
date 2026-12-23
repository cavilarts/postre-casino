import { createSignal, For, onSettled, Show } from "solid-js";
import { ApiError, getTable, loadIdentity, loadLook, socketUrl } from "../api";
import { ActionBar } from "../components/ActionBar";
import { Card } from "../components/Card";
import { Croupier } from "../components/Croupier";
import { SeatSpot } from "../components/Seat";
import { Sidebar } from "../components/Sidebar";
import { boardDelay, dealBoard, dealHand, type DealContext, TURN_MS } from "../dealing";
import type { Action, ClientMessage, ServerMessage, TableView } from "../types";
import { BTN, CARD_BACK_PATTERN, GHOST_BTN, INPUT, PANEL } from "../ui";
import { copyText } from "../utils/clipboard";
import { errorMessage } from "../utils/errors";
import { formatChips } from "../utils/format";
import { TABLE_STAGE_LABELS } from "../utils/labels";
import { isLocalHost, tableInviteUrl } from "../utils/table";
import { remainingFraction, secondsRemaining } from "../utils/time";

const TABLE_CLOSED =
  "This table no longer exists. It may have closed after sitting idle, or the server restarted.";
const CONNECTION_LOST = "Lost connection to the table.";
const OFFLINE = "Reconnecting to the table. Try again in a moment.";
const LEAVING = "Standing up once the connection is back. Press Lobby again to leave now.";
const COPY_FAILED = "Couldn't copy. Copy the invite link from the box below.";
const LOCAL_LINK = "Link copied, but it only works on this computer. Open the table at your network address to invite friends.";
/** Reconnect attempts in a row without the socket opening before giving up. */
const MAX_RETRIES = 6;

/** Waits 1.5s, 3s, 6s... up to 15s between reconnect attempts. */
function retryDelay(attempt: number): number {
  return Math.min(1500 * 2 ** (attempt - 1), 15000);
}

const NOTICE = "mx-auto my-[60px] flex flex-col items-center gap-3.5 text-center text-muted";

const SHOE_FACE = `absolute h-[34px] w-14 ${CARD_BACK_PATTERN} shadow-pixel-xs`;

export function TablePage(props: { code: string; navigate: (to: string) => void }) {
  const [view, setView] = createSignal<TableView | null>(null);
  const [fatal, setFatal] = createSignal<string | null>(null);
  const [connected, setConnected] = createSignal(false);
  const [toast, setToast] = createSignal<string | null>(null);
  const [clock, setClock] = createSignal(Date.now());
  const [deadline, setDeadline] = createSignal<number | null>(null);
  const [copied, setCopied] = createSignal(false);
  /** Shows the invite link in a selectable box, for when copying it isn't possible. */
  const [inviteBox, setInviteBox] = createSignal(false);
  const [dealing, setDealing] = createSignal(false);
  /** "← Lobby" pressed while reconnecting: stand up as soon as the socket opens, then leave. */
  const [leaving, setLeaving] = createSignal(false);

  let socket: WebSocket | null = null;
  let toastTimer: number | undefined;
  let dealTimer: number | undefined;
  let feltEl: HTMLElement | undefined;
  let layerEl: HTMLElement | undefined;
  let shoeEl: HTMLElement | undefined;
  let inviteInput: HTMLInputElement | undefined;
  let lastHand = -1;
  let lastBoard = 0;
  /** Skips the backoff wait and reconnects now; set while a retry is pending. */
  let retryNow: (() => void) | undefined;
  /** Starts reconnecting again after giving up (the CONNECTION_LOST notice's button). */
  let tryAgain: (() => void) | undefined;

  /** Sends to the server, or says why it can't. Returns whether it was sent. */
  const send = (message: ClientMessage): boolean => {
    if (socket?.readyState !== WebSocket.OPEN) {
      notify(OFFLINE);
      return false;
    }
    socket.send(JSON.stringify(message));
    return true;
  };

  const notify = (text: string) => {
    setToast(text);
    clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => setToast(null), 4000);
  };

  /** Runs deal animations before the new view renders, so card reveal timing matches the flights. */
  const animateDeal = (state: TableView) => {
    const ctx = dealContext();
    if (!ctx) return;
    if (lastHand !== -1 && state.handId !== lastHand) {
      const inHand = state.seats.flatMap(s => (s && s.inHand ? [s.seat] : []));
      if (inHand.length >= 2) {
        dealHand(ctx, inHand, state.button, state.maxSeats);
        setDealing(true);
        clearTimeout(dealTimer);
        dealTimer = window.setTimeout(() => setDealing(false), 1200);
      }
      lastBoard = 0;
    }
    if (lastHand !== -1 && state.board.length > lastBoard) {
      dealBoard(ctx, lastBoard, state.board.length);
    }
    lastHand = state.handId;
    lastBoard = state.board.length;
  };

  const dealContext = (): DealContext | null =>
    feltEl && layerEl && shoeEl ? { felt: feltEl, layer: layerEl, shoe: shoeEl } : null;

  onSettled(() => {
    let disposed = false;
    let retry: number | undefined;
    let failures = 0;

    const scheduleRetry = () => {
      failures += 1;
      if (failures > MAX_RETRIES) {
        setFatal(CONNECTION_LOST);
        return;
      }
      const run = () => {
        retryNow = undefined;
        reconnect();
      };
      retry = window.setTimeout(run, retryDelay(failures));
      retryNow = () => {
        clearTimeout(retry);
        run();
      };
    };

    const connect = () => {
      const ws = new WebSocket(socketUrl(props.code, loadIdentity()));
      socket = ws;
      ws.onopen = () => {
        failures = 0;
        retryNow = undefined;
        setConnected(true);
        if (leaving()) {
          ws.send(JSON.stringify({ type: "stand" } satisfies ClientMessage));
          props.navigate("/");
        }
      };
      ws.onmessage = event => {
        const message = JSON.parse(event.data) as ServerMessage;
        if (message.type === "state") {
          const state = message.state;
          animateDeal(state);
          setDeadline(state.turnMsLeft === null ? null : Date.now() + state.turnMsLeft);
          setView(state);
        } else {
          notify(message.message);
        }
      };
      ws.onclose = () => {
        setConnected(false);
        if (!disposed) scheduleRetry();
      };
    };

    // A closed socket can mean the table was removed for being idle; check
    // before retrying so the page says so instead of reconnecting forever.
    const reconnect = () => {
      getTable(props.code)
        .then(() => {
          if (!disposed) connect();
        })
        .catch(error => {
          if (disposed) return;
          if (error instanceof ApiError && error.status === 404) {
            setFatal(TABLE_CLOSED);
          } else {
            scheduleRetry();
          }
        });
    };

    tryAgain = () => {
      failures = 0;
      setFatal(null);
      reconnect();
    };

    getTable(props.code)
      .then(() => {
        if (!disposed) connect();
      })
      .catch(error => {
        if (disposed) return;
        setFatal(errorMessage(error, "Could not open table"));
      });

    const ticker = window.setInterval(() => setClock(Date.now()), 200);

    return () => {
      disposed = true;
      clearInterval(ticker);
      clearTimeout(retry);
      clearTimeout(dealTimer);
      socket?.close();
    };
  });

  const secondsLeft = () => secondsRemaining(deadline(), clock());

  const turnFraction = () => remainingFraction(deadline(), clock(), TURN_MS);

  const seatNumbers = () => Array.from({ length: view()?.maxSeats ?? 0 }, (_, i) => i);

  const croupierLine = () => {
    const v = view();
    if (!v) return "Welcome in!";
    if (v.you !== null && v.toAct === v.you) return "Your move!";
    if (v.you !== null && v.seats[v.you]?.sittingOut) return "You're sitting out. Come back when you're ready.";
    if (v.toAct !== null && v.seats[v.toAct]) return `${v.seats[v.toAct]!.name}, your action.`;
    switch (v.stage) {
      case "waiting":
        return "Pull up a chair. Two players start the game.";
      case "preflop":
        return "Place your bets, please.";
      case "showdown":
        return "Let's see those hands.";
      default:
        return "Action on the board.";
    }
  };

  const inviteUrl = () => tableInviteUrl(props.code);

  const copyInvite = async (viaMenu = false) => {
    if (!(await copyText(inviteUrl()))) {
      setInviteBox(true);
      notify(COPY_FAILED);
      // Select the link once the box renders, so a single Ctrl/Cmd+C copies it.
      setTimeout(() => {
        inviteInput?.focus();
        inviteInput?.select();
      });
      return;
    }
    if (isLocalHost(location.hostname)) notify(LOCAL_LINK);
    // The menu closes on selection, so confirm with a toast instead of the button label.
    else if (viaMenu) notify("Invite link copied");
    setCopied(true);
    setTimeout(() => setCopied(false), 1500);
  };

  const leave = () => {
    const v = view();
    const seated = v !== null && v.you !== null;
    // A stand sent now would be dropped and the seat kept, so wait for the
    // connection unless this is the second press.
    if (seated && !connected() && !leaving()) {
      setLeaving(true);
      notify(LEAVING);
      retryNow?.();
      return;
    }
    if (seated && connected()) send({ type: "stand" });
    props.navigate("/");
  };

  interface TableAction {
    label: string;
    run: (viaMenu?: boolean) => void;
    title?: string;
    /** Needs the server, so it is disabled while reconnecting. */
    online?: boolean;
  }

  /** Table actions: a row of buttons on desktop, the ⋯ menu below `lg`. */
  const tableActions = (): TableAction[] => {
    const v = view();
    // Matches the server: only a seated human who isn't leaving may manage bots.
    const canManageBots = !!v && v.you !== null && !v.seats[v.you]?.leaving;
    return [
      { label: copied() ? "Link copied" : "Invite friends", run: copyInvite, title: inviteUrl() } as TableAction,
      ...(canManageBots ? [{ label: "+ Bot", run: () => send({ type: "addBot" }), online: true }] : []),
      ...(canManageBots && v.seats.some(s => s?.isBot)
        ? [{ label: "Remove bots", run: () => send({ type: "removeBots" }), online: true }]
        : []),
      ...(v && v.you !== null ? [{ label: "Stand up", run: () => send({ type: "stand" }), online: true }] : []),
    ];
  };

  const [menuOpen, setMenuOpen] = createSignal(false);
  let menuEl: HTMLDivElement | undefined;
  let menuButton: HTMLButtonElement | undefined;

  const closeMenu = (refocus = false) => {
    setMenuOpen(false);
    if (refocus) menuButton?.focus();
  };

  onSettled(() => {
    const onPointerDown = (event: PointerEvent) => {
      if (menuOpen() && menuEl && !menuEl.contains(event.target as Node)) closeMenu();
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  });

  const sit = (seat: number) => send({ type: "sit", seat, look: loadLook() });
  const act = (action: Action) => send({ type: "act", action });

  return (
    <div class="flex min-h-[100dvh] flex-col gap-3 px-5 pt-4 pb-6 lg:h-[100dvh] lg:min-h-0 lg:gap-2 lg:overflow-hidden lg:px-4 lg:pt-2.5 lg:pb-3">
      <header class="mx-auto flex w-full max-w-[1280px] items-center gap-4 max-lg:gap-2.5 lg:flex-none">
        <button
          class={`${GHOST_BTN} flex-none max-lg:px-2`}
          onClick={leave}
          aria-label={leaving() ? "Leave now without standing up" : "Back to lobby"}
        >
          ← <span class="max-sm:hidden">{leaving() ? "Leaving…" : "Lobby"}</span>
        </button>
        <div class="flex min-w-0 flex-1 flex-col gap-1.5 max-lg:gap-1">
          <h1 class="truncate text-sm max-sm:text-xs">{view()?.name ?? "Table"}</h1>
          <span class="truncate text-xl text-muted max-sm:text-lg">
            Blinds {view()?.smallBlind ?? "–"}/{view()?.bigBlind ?? "–"} · Buy-in{" "}
            {view() ? formatChips(view()!.buyIn) : "–"}
          </span>
        </div>
        <div class="flex flex-none items-center gap-2.5">
          <span
            class={[
              "border-[3px] bg-wood-dark px-2 text-xl",
              connected() ? "border-green-dark text-[#bff0a0]" : "border-wood text-muted",
            ]}
            role="status"
            title={connected() ? "Connected" : "Reconnecting…"}
          >
            {connected() ? "Live" : <span aria-label="Reconnecting…">…</span>}
          </span>
          <For each={tableActions()}>
            {action => (
              <button
                class={`${GHOST_BTN} max-lg:hidden`}
                onClick={() => action.run()}
                title={action.title}
                disabled={action.online && !connected()}
              >
                {action.label}
              </button>
            )}
          </For>
          <div
            class="relative lg:hidden"
            ref={el => (menuEl = el)}
            onKeyDown={event => {
              if (event.key === "Escape" && menuOpen()) closeMenu(true);
            }}
          >
            <button
              ref={el => (menuButton = el)}
              class={`${GHOST_BTN} px-3`}
              aria-label="More actions"
              aria-expanded={menuOpen() ? "true" : "false"}
              aria-controls="table-actions"
              onClick={() => setMenuOpen(open => !open)}
            >
              ⋯
            </button>
            <Show when={menuOpen()}>
              <div
                id="table-actions"
                class="absolute right-0 top-full z-50 mt-2 flex min-w-[190px] flex-col gap-2 border-4 border-wood bg-parchment p-2 shadow-pixel"
              >
                <For each={tableActions()}>
                  {action => (
                    <button
                      class={`${GHOST_BTN} w-full text-left`}
                      title={action.title}
                      disabled={action.online && !connected()}
                      onClick={() => {
                        action.run(true);
                        closeMenu(true);
                      }}
                    >
                      {action.label}
                    </button>
                  )}
                </For>
              </div>
            </Show>
          </div>
        </div>
      </header>

      <Show when={inviteBox()}>
        <div class={`${PANEL} mx-auto flex w-full max-w-[1280px] items-center gap-2.5 px-3 py-2 max-sm:flex-wrap lg:flex-none`}>
          <label for="invite-link" class="flex-none text-xl">
            Invite link
          </label>
          <input
            id="invite-link"
            class={`${INPUT} flex-1 text-xl`}
            readonly
            value={inviteUrl()}
            ref={el => (inviteInput = el)}
            onFocus={event => event.currentTarget.select()}
            onClick={event => event.currentTarget.select()}
          />
          <button class={`${GHOST_BTN} flex-none`} onClick={() => setInviteBox(false)} aria-label="Hide invite link">
            Done
          </button>
        </div>
      </Show>

      {fatal() ? (
        <div class={`${NOTICE} ${PANEL} max-w-md px-6 py-5`} role="alert">
          <p class="m-0 text-[22px] text-red">{fatal()}</p>
          <div class="flex flex-wrap justify-center gap-3">
            <Show when={fatal() === CONNECTION_LOST}>
              <button class={BTN} onClick={() => tryAgain?.()}>
                Try again
              </button>
            </Show>
            <button class={BTN} onClick={() => props.navigate("/")}>
              Back to lobby
            </button>
          </div>
        </div>
      ) : view() === null ? (
        <div class={NOTICE}>Connecting to the table…</div>
      ) : (
        <div class="mx-auto grid w-full max-w-[1280px] flex-1 grid-cols-[minmax(0,1fr)_330px] gap-4.5 max-lg:grid-cols-1 lg:min-h-0 lg:flex-auto lg:grid-rows-[minmax(0,1fr)]">
          <main class="flex min-w-0 flex-col gap-3.5 lg:h-full lg:min-h-0 lg:gap-2">
            <div class="relative flex flex-1 flex-col pt-32 max-sm:pt-20 lg:min-h-0">
              <div
                class={[
                  "relative z-20 aspect-[16/10.2] min-h-[360px] w-full flex-1 max-sm:min-h-0 lg:aspect-auto lg:min-h-[240px]",
                  // Phones stack seats down the sides, so bigger tables need a taller felt.
                  view()!.maxSeats > 6 ? "max-sm:aspect-[1/1.5]" : "max-sm:aspect-[1/1.1]",
                ]}
                ref={el => (feltEl = el)}
              >
                <div class="absolute inset-x-0 top-[calc(8%_-_48px)] flex justify-center max-sm:origin-bottom max-sm:scale-75">
                  <Croupier line={croupierLine()} dealing={dealing()} />
                </div>

                <div class="absolute inset-x-[12%] inset-y-[8%]">
                  <div class="absolute inset-0 rounded-[50%] bg-wood-dark shadow-[6px_6px_0_var(--color-wood-dark)]" />
                  <div class="absolute inset-[6px] rounded-[50%] bg-wood" />
                  <div class="absolute inset-[10px] rounded-[50%] bg-wood-light" />
                  <div class="absolute inset-6 rounded-[50%] bg-felt-1 bg-[conic-gradient(var(--color-felt-1)_25%,var(--color-felt-2)_0_50%,var(--color-felt-1)_0_75%,var(--color-felt-2)_0)] bg-[length:16px_16px] shadow-[inset_0_0_0_4px_var(--color-wood-dark)]" />
                </div>

                <div class="absolute inset-0 z-10">
                  <div class="absolute left-1/2 top-[14%] z-[3] h-10 w-14 -translate-x-1/2" ref={el => (shoeEl = el)} aria-hidden="true">
                    <span class={`${SHOE_FACE} left-0`} />
                    <span class={`${SHOE_FACE} left-0.5 top-[3px]`} />
                    <span class={`${SHOE_FACE} left-1 top-1.5`} />
                  </div>

                  <div class="pointer-events-none absolute left-1/2 top-1/2 flex w-[70%] -translate-x-1/2 -translate-y-1/2 flex-col items-center gap-2.5 text-center max-sm:top-[44%] max-sm:w-[50%] max-sm:gap-1.5">
                    <div class="font-display text-[9px] tracking-[0.04em] text-cream [text-shadow:2px_2px_0_var(--color-wood-dark)]">
                      {TABLE_STAGE_LABELS[view()!.stage]}
                    </div>
                    <div
                      class="flex min-h-[100px] flex-wrap items-center justify-center gap-2.5 max-sm:min-h-[42px] max-sm:gap-1"
                      data-board
                    >
                      <For each={view()!.board}>
                        {(code, i) => (
                          <Card
                            code={code}
                            delay={boardDelay(i())}
                            class="h-24 w-[68px] max-sm:h-[42px] max-sm:w-[30px]"
                            board
                          />
                        )}
                      </For>
                      {view()!.board.length === 0 ? <span class="text-3xl text-white/40">—</span> : null}
                    </div>
                    <div class="border-[3px] border-wood-dark bg-gold px-2.5 py-1.5 font-display text-[11px] text-wood-dark shadow-pixel-sm">
                      Pot {formatChips(view()!.pot)}
                    </div>
                    {view()!.stage === "showdown" && view()!.awards.length > 0 ? (
                      <div class="flex flex-col border-[3px] border-gold bg-[rgb(43_26_16_/_0.8)] px-2.5 py-0.5 text-2xl text-cream">
                        <For each={view()!.awards}>
                          {award => (
                            <div>
                              {view()!.seats[award.seat]?.name ?? `Seat ${award.seat + 1}`} wins{" "}
                              {formatChips(award.amount)}
                              {award.hand ? ` · ${award.hand}` : ""}
                            </div>
                          )}
                        </For>
                      </div>
                    ) : null}
                  </div>

                  <div class="pointer-events-none absolute inset-0 z-[6] overflow-visible" ref={el => (layerEl = el)} aria-hidden="true" />

                  <For each={seatNumbers()}>
                    {seat => (
                      <SeatSpot
                        seat={seat}
                        view={view()!}
                        secondsLeft={secondsLeft()}
                        fraction={turnFraction()}
                        canSit={connected() && view()!.you === null && view()!.seats[seat] === null}
                        onSit={sit}
                      />
                    )}
                  </For>
                </div>
              </div>
            </div>

            {view()!.yourHand ? (
              <div class="flex items-center justify-center gap-3 self-center border-[3px] border-wood bg-parchment px-3.5 py-1.5 text-ink shadow-pixel-sm">
                <span class="text-xl text-[#6b5232]">Your hand</span>
                <span class="font-display text-[11px] text-ink">{view()!.yourHand}</span>
              </div>
            ) : null}

            {view()!.actions ? (
              <ActionBar
                actions={view()!.actions!}
                pot={view()!.pot}
                currentBet={view()!.currentBet}
                hole={view()!.you !== null ? (view()!.seats[view()!.you!]?.hole ?? []) : []}
                handName={view()!.yourHand}
                onAct={act}
                disabled={!connected()}
              />
            ) : view()!.you !== null && view()!.seats[view()!.you!]?.sittingOut ? (
              <div class="flex items-center justify-center gap-3 p-1.5 text-center text-2xl text-cream [text-shadow:2px_2px_0_var(--color-wood-dark)] max-sm:flex-col max-sm:gap-1.5 lg:p-0.5 lg:text-[22px]">
                <span>You're sitting out after missing your turn.</span>
                <button class={BTN} onClick={() => send({ type: "sitIn" })} disabled={!connected()}>
                  Sit back in
                </button>
              </div>
            ) : (
              <div class="p-1.5 text-center text-2xl text-cream [text-shadow:2px_2px_0_var(--color-wood-dark)] lg:p-0.5 lg:text-[22px]">
                {view()!.you === null
                  ? "Pick an open seat to join the table."
                  : view()!.stage === "waiting"
                    ? "Waiting for at least two players with chips. The hand starts automatically."
                    : view()!.stage === "showdown"
                      ? "Next hand starts in a few seconds."
                      : `Waiting for ${view()!.seats[view()!.toAct ?? -1]?.name ?? "the next player"}…`}
              </div>
            )}

            {toast() ? (
              <div
                role="status"
                class="fixed bottom-6 left-1/2 z-40 max-w-[calc(100vw-32px)] -translate-x-1/2 border-4 border-wood-dark bg-[#f5c2b5] px-4 py-2 text-[22px] text-wood-dark shadow-pixel max-sm:top-16 max-sm:bottom-auto max-sm:text-xl"
              >
                {toast()}
              </div>
            ) : null}
          </main>

          <Sidebar
            log={view()!.log}
            chat={view()!.chat}
            viewers={view()!.viewers}
            onChat={text => send({ type: "chat", text })}
            disabled={!connected()}
          />
        </div>
      )}
    </div>
  );
}
