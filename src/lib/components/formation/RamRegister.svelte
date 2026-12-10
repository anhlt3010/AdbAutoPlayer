<script lang="ts">
  import { readRamFormation, registerFormation } from "#pytauri/apiClient.ts";
  import { t } from "#lib/i18n/i18n.ts";
  import FormationGrid from "#lib/components/formation/FormationGrid.svelte";
  import type { RamFormation } from "#lib/formation/types.ts";

  interface Props {
    profileIndex: number;
  }

  let { profileIndex }: Props = $props();

  // A read older than this cannot be registered: the field may have changed.
  const READ_TTL_MS = 120_000;
  const CLOCK_TICK_MS = 5_000;

  // The last successful read: the units the register button sends, unchanged.
  let ram = $state<RamFormation | null>(null);
  let problem = $state<string | null>(null);
  let reading = $state(false);
  let registering = $state(false);
  let confirming = $state(false);
  let registerMessage = $state<string | null>(null);
  // Only the newest read may update the page.
  let latestRead = 0;
  let readAt = $state<number | null>(null);
  let now = $state(Date.now());

  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), CLOCK_TICK_MS);
    return () => clearInterval(timer);
  });

  // Another profile has its own game and password: forget the read of the old one.
  $effect(() => {
    void profileIndex;
    latestRead++;
    ram = null;
    readAt = null;
    problem = null;
    registerMessage = null;
    confirming = false;
    reading = false;
  });

  const units = $derived(ram?.units ?? []);
  const fewer = $derived(
    ram?.deploy_limit != null && units.length < ram.deploy_limit,
  );
  const stale = $derived(readAt !== null && now - readAt > READ_TTL_MS);
  const readTime = $derived(
    readAt === null ? "" : new Date(readAt).toLocaleTimeString(),
  );
  const canRegister = $derived(
    ram !== null &&
      ram.status === "ok" &&
      units.length > 0 &&
      !reading &&
      !registering &&
      !stale,
  );

  function readProblem(result: RamFormation): string {
    const message = result.message ?? "";
    switch (result.status) {
      case "not_on_preparation":
        return $t(
          "Open the battle preparation screen of a story stage (not during a fight).",
        );
      case "no_device":
        return $t("No device found.");
      case "no_root":
        return $t("Root is needed to read the game's memory.");
      case "game_not_running":
        return $t("The game is not running.");
      case "empty_field":
        return $t("No unit on the field.");
      case "unmapped_unit":
        return $t("A unit is not in the tatari database: {{message}}", {
          message,
        });
      case "unsupported_stage":
        return $t("This is not a normal story stage ({{message}}).", {
          message,
        });
      case "unsupported":
        return $t(
          "The game's memory layout is not supported (the game may have been updated).",
        );
      default:
        return $t("Could not read the game: {{message}}", { message });
    }
  }

  async function read() {
    if (reading) {
      return;
    }
    const request = ++latestRead;
    reading = true;
    ram = null;
    readAt = null;
    problem = null;
    registerMessage = null;
    confirming = false;
    try {
      const result = await readRamFormation({ profile_index: profileIndex });
      if (request !== latestRead) {
        return;
      }
      if (result.status === "ok") {
        ram = result;
        readAt = Date.now();
        now = readAt;
      } else {
        problem = readProblem(result);
      }
    } catch (error) {
      if (request === latestRead) {
        problem = $t("Could not read the game: {{message}}", {
          message: String(error),
        });
      }
    } finally {
      if (request === latestRead) {
        reading = false;
      }
    }
  }

  function registerText(status: string, message: string): string {
    switch (status) {
      case "added":
        return $t("Registered on the server.");
      case "duplicate":
        return $t("The server already has this formation.");
      case "no_password":
        return $t(
          "Enter the server password in the Clash of Critters settings first.",
        );
      case "wrong_password":
        return $t("Wrong server password.");
      case "locked":
        return $t("Too many wrong attempts, try again later.");
      case "rejected":
        return $t("The server rejected the formation: {{message}}", {
          message,
        });
      case "unreachable":
        return $t("The server cannot be reached.");
      default:
        return $t("Could not register: {{message}}", { message });
    }
  }

  async function register() {
    const shown = ram;
    if (!canRegister || shown === null || shown.stage == null) {
      return;
    }
    registering = true;
    confirming = false;
    registerMessage = null;
    try {
      const result = await registerFormation({
        profile_index: profileIndex,
        stage: shown.stage,
        level: shown.level ?? null,
        units: (shown.units ?? []).map(({ row, col, evolution_id }) => ({
          row,
          col,
          evolution_id,
        })),
      });
      registerMessage = registerText(result.status, result.message ?? "");
    } catch (error) {
      registerMessage = registerText("error", String(error));
    } finally {
      registering = false;
    }
  }
</script>

<section class="ram">
  <div class="row">
    <button class="btn" disabled={reading || registering} onclick={read}>
      {$t("Read from RAM")}
    </button>
    <button
      class="btn"
      disabled={!canRegister || confirming}
      onclick={() => (confirming = true)}
    >
      {$t("Register formation")}
    </button>
  </div>

  {#if reading}
    <p class="note">
      {$t("Reading RAM (the first read can take about 30 seconds)...")}
    </p>
  {/if}
  {#if problem}
    <p class="problem">{problem}</p>
  {/if}

  {#if ram && ram.status === "ok"}
    <p class="note">
      <strong>{ram.stage}</strong>
      {#if ram.is_boss}
        · {$t("Boss stage")}
      {/if}
      {#if ram.level != null}
        · Lv {ram.level}
      {/if}
    </p>
    {#if ram.deploy_limit != null}
      <p class={fewer ? "problem" : "note"}>
        {#if fewer}
          {$t("Only {{count}}/{{limit}} units on the field.", {
            count: String(units.length),
            limit: String(ram.deploy_limit),
          })}
        {:else}
          {$t("{{count}}/{{limit}} units", {
            count: String(units.length),
            limit: String(ram.deploy_limit),
          })}
        {/if}
      </p>
    {/if}
    <p class={stale ? "problem" : "note"}>
      {stale
        ? $t("This read is old. Read again before registering.")
        : $t("Read at {{time}}", { time: readTime })}
    </p>
    <FormationGrid {units} sprites={ram.sprites ?? {}} />
  {/if}

  {#if confirming && ram?.stage != null}
    <div class="row">
      <span class="note">
        {$t("Register the formation shown for stage {{stage}}?", {
          stage: ram.stage,
        })}
      </span>
      <button class="btn" onclick={register}>{$t("Register")}</button>
      <button class="btn" onclick={() => (confirming = false)}>
        {$t("Cancel")}
      </button>
    </div>
  {/if}
  {#if registering}
    <p class="note">{$t("Registering...")}</p>
  {:else if registerMessage}
    <p class="note">{registerMessage}</p>
  {/if}
</section>

<style>
  .ram {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .btn {
    padding: 4px 12px;
    border-radius: 6px;
    background: var(--bg-2);
    color: var(--text-2, var(--text-1));
    border: 1px solid var(--line);
    cursor: pointer;
  }

  .btn:disabled {
    opacity: 0.4;
    cursor: not-allowed;
  }

  .btn:not(:disabled):hover {
    color: var(--text-1);
  }

  .note {
    margin: 0;
    font-size: 12px;
    color: var(--text-3);
  }

  .problem {
    margin: 0;
    font-size: 13px;
    color: var(--accent);
  }
</style>
