import { createSignal } from "solid-js";
import { loadLook, saveLook, saveName } from "../api";
import { AvatarCreator } from "../components/AvatarCreator";
import { Logo } from "../components/Logo";
import { BTN_PRIMARY, GHOST_BTN, PANEL } from "../ui";

/**
 * Asks a first-time visitor for a name and character before they reach a table
 * through an invite link, which skips the lobby where that normally happens.
 */
export function JoinGate(props: { code: string; onReady: () => void; navigate: (to: string) => void }) {
  const [name, setName] = createSignal("");
  const [look, setLook] = createSignal(loadLook());
  const [nameError, setNameError] = createSignal<string | null>(null);
  let nameInput: HTMLInputElement | undefined;

  const onSubmit = (event: SubmitEvent) => {
    event.preventDefault();
    const trimmed = name().trim();
    if (!trimmed) {
      setNameError("Choose a name so others know who you are");
      nameInput?.focus();
      return;
    }
    saveName(trimmed);
    saveLook(look());
    props.onReady();
  };

  return (
    <div class="mx-auto max-w-[440px] px-4 pt-7 pb-[60px]">
      <header class="mb-6 flex items-center gap-4">
        <Logo height={45} class="block shrink-0 shadow-pixel" decorative />
        <div>
          <h1 class="text-xl text-cream">Postre Poker</h1>
          <p class="mt-2 text-[22px] text-muted">You're invited to table {props.code}</p>
        </div>
      </header>

      <form class={`${PANEL} flex flex-col gap-4`} onSubmit={onSubmit}>
        <div>
          <h2 class="text-xs [text-shadow:none]">Your player</h2>
          <p class="mt-1 text-[#7a6442]">Pick a character and a name. This is how you appear at every table.</p>
        </div>
        <AvatarCreator
          look={look()}
          onChange={setLook}
          name={name()}
          onNameChange={value => {
            setName(value);
            if (value.trim()) setNameError(null);
          }}
          nameError={nameError()}
          nameRef={el => {
            nameInput = el;
            setTimeout(() => el.focus());
          }}
        />
        <div class="flex items-center justify-between gap-3">
          <button type="button" class={GHOST_BTN} onClick={() => props.navigate("/")}>
            ← Lobby
          </button>
          <button type="submit" class={BTN_PRIMARY}>
            Join table
          </button>
        </div>
      </form>
    </div>
  );
}
