<script>
    import ToggleSetting from "../../settings/ToggleSetting.svelte";
    import DirectorySelectorSetting from "../../settings/DirectorySelectorSetting.svelte";
    import {onMount} from "svelte";
    import {invoke} from "@tauri-apps/api/core";
    import Description from "../../settings/Description.svelte";
    import {_} from "svelte-i18n";

    export let options;

    const DEFAULT_WINDOW_SIZE = { width: 854, height: 480 };
    const MIN_DIMENSION = 1;
    const MAX_DIMENSION = 16384;

    let installation = null;
    let customWindowSize = options.start.windowSize != null;
    let widthText = String(options.start.windowSize?.width ?? DEFAULT_WINDOW_SIZE.width);
    let heightText = String(options.start.windowSize?.height ?? DEFAULT_WINDOW_SIZE.height);

    function clampDimension(value) {
        return Math.min(MAX_DIMENSION, Math.max(MIN_DIMENSION, value));
    }

    function handleWindowSizeToggle() {
        if (customWindowSize) {
            options.start.windowSize = { ...DEFAULT_WINDOW_SIZE };
            widthText = String(DEFAULT_WINDOW_SIZE.width);
            heightText = String(DEFAULT_WINDOW_SIZE.height);
        } else {
            options.start.windowSize = null;
        }
    }

    function handleDimensionInput(axis, event) {
        const digits = event.target.value.replace(/\D+/g, "");
        event.target.value = digits;

        if (axis === "width") {
            widthText = digits;
        } else {
            heightText = digits;
        }

        if (digits.length > 0 && options.start.windowSize) {
            const parsed = Number.parseInt(digits, 10);
            if (Number.isFinite(parsed)) {
                options.start.windowSize = {
                    ...options.start.windowSize,
                    [axis]: clampDimension(parsed),
                };
            }
        }
    }

    function handleDimensionBlur(axis) {
        if (!options.start.windowSize) {
            return;
        }
        const current = options.start.windowSize[axis];
        const normalized = Number.isInteger(current)
            ? clampDimension(current)
            : DEFAULT_WINDOW_SIZE[axis];
        options.start.windowSize = {
            ...options.start.windowSize,
            [axis]: normalized,
        };
        if (axis === "width") {
            widthText = String(normalized);
        } else {
            heightText = String(normalized);
        }
    }

    async function getInstallation() {
        try {
            installation = await invoke("get_minecraft_installation", {
                customPath: options.start.installation.customPath || null 
            });
        } catch (e) {
            console.error("Failed to get vanilla status:", e);
        }
    }

    onMount(getInstallation);
    $: if (options.start.installation.customPath !== undefined) {
        getInstallation();
    }
</script>

<Description description={$_("settings.minecraft.description")} />

<DirectorySelectorSetting
        title={$_("settings.minecraft.directory")}
        placeholder={installation?.path || $_("settings.minecraft.autoDetect")}
        bind:value={options.start.installation.customPath}
        windowTitle={$_("settings.minecraft.directoryWindowTitle")}
/>

{#if installation}
    <ToggleSetting
        title={$_("settings.minecraft.linkWorlds", { values: { count: installation.saves_count } })}
        disabled={false}
        bind:value={options.start.installation.useVanillaSaves}
    />

    <ToggleSetting
        title={$_("settings.minecraft.linkResourcePacks", { values: { count: installation.resource_packs_count } })}
        disabled={false}
        bind:value={options.start.installation.useVanillaResourcePacks}
    />

    <ToggleSetting
        title={$_("settings.minecraft.linkShaderPacks", { values: { count: installation.shader_packs_count } })}
        disabled={false}
        bind:value={options.start.installation.useVanillaShaderPacks}
    />
{:else}
    <Description description={$_("settings.minecraft.notFound")}/>
{/if}

<ToggleSetting
    title={$_("settings.minecraft.customWindowSize")}
    disabled={false}
    bind:value={customWindowSize}
    on:change={handleWindowSizeToggle}
/>

{#if customWindowSize}
    <div class="window-size-inputs">
        <label class="dimension-field">
            <span class="dimension-title">{$_("settings.minecraft.windowWidth")}</span>
            <input
                class="dimension-input"
                type="text"
                inputmode="numeric"
                pattern="[0-9]*"
                value={widthText}
                on:input={e => handleDimensionInput("width", e)}
                on:blur={() => handleDimensionBlur("width")}
            />
        </label>
        <label class="dimension-field">
            <span class="dimension-title">{$_("settings.minecraft.windowHeight")}</span>
            <input
                class="dimension-input"
                type="text"
                inputmode="numeric"
                pattern="[0-9]*"
                value={heightText}
                on:input={e => handleDimensionInput("height", e)}
                on:blur={() => handleDimensionBlur("height")}
            />
        </label>
    </div>
{/if}

<style>
    .window-size-inputs {
        display: grid;
        grid-template-columns: 1fr 1fr;
        gap: 15px;
    }

    .dimension-field {
        display: flex;
        flex-direction: column;
        gap: 5px;
    }

    .dimension-title {
        color: white;
    }

    .dimension-input {
        width: 100%;
        background-color: rgba(0, 0, 0, .26);
        border: none;
        border-bottom: solid 1px #4677FF;
        color: white;
        font-family: "Inter", sans-serif;
        padding: 5px;
        border-radius: 3px;
    }
</style>
