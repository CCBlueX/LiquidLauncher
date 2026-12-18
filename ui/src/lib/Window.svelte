<script>
    import {invoke} from "@tauri-apps/api/core";
    import {listen} from "@tauri-apps/api/event";
    import {message} from "@tauri-apps/plugin-dialog";
    import {exit} from "@tauri-apps/plugin-process";
    import {onMount} from "svelte";
    import {_} from "svelte-i18n";
    import {bundled, languages, useLanguage} from "../i18n.js";
    import MainScreen from "./main/MainScreen.svelte";
    import LoginScreen from "./login/LoginScreen.svelte";
    import LoadingScreen from "./main/LoadingScreen.svelte";
    import ErrorScreen from "./main/ErrorScreen.svelte";
    import NonSecureConnectionScreen from "./main/NonSecureConnectionScreen.svelte";
    import WindowFrame from "./common/WindowFrame.svelte";

    let loading = true;
    let error = null;
    let options = null;
    let client = null;
    let systemLocale = null;

    $: if (options) useLanguage(options.launcher.language ?? systemLocale);

    // Asks if the user allows non-secure connections
    let allowNonSecure = false;

    // Set once the launcher starts updating itself, drives the splash progress bar
    let updateProgress = null;

    async function handleUpdate() {
        const unlisten = await listen("progress-update", (event) => {
            const { type, value } = event.payload;
            updateProgress ??= { value: 0, max: 0, label: null, speed: 0 };

            switch (type) {
                case "max":
                    updateProgress.max = value;
                    break;
                case "progress":
                    updateProgress.value = value;
                    break;
                case "label":
                    updateProgress.label = value;
                    break;
                case "speed":
                    updateProgress.speed = value;
                    break;
            }
        });

        try {
            await invoke("check_for_updates");
        } catch (e) {
            console.error("Update process failed:", e);
            await message($_("update.failed", { values: { error: `${e}` } }), {
                title: $_("update.failedTitle"),
                kind: "error"
            });
        } finally {
            unlisten();
            updateProgress = null;
        }
    }

    async function setupOptions() {
        try {
            const [loaded, system] = await Promise.all([invoke("get_options"), invoke("sys_locale")]);
            systemLocale = system;
            options = {
                store: async function () {
                    console.debug("Storing options...", options);
                    try {
                        await invoke("store_options", {options});
                    } catch (error) {
                        console.error("Failed to store options:", error);
                        throw error;
                    }
                },
                ...loaded
            };
            console.debug("Options loaded:", options);
        } catch (e) {
            console.error("Failed to load options:", e);

            error = {
                message: $_("errors.options"),
                error: e
            };
        }
    }

    async function setupClient() {
        try {
            client = await invoke("setup_client", {
                sessionToken: options.launcher.sessionToken
            });
            console.info("API Client has been set up", client);
        } catch (e) {
            console.error("Failed to set up API client:", e);
            error = {
                message: $_("errors.api"),
                error: e
            };
        }
    }

    async function checkSystem() {
        try {
            await invoke("check_system");
        } catch (e) {
            // We want to continue allowing the user to use the launcher even 
            // if the system check fails
            alert($_("errors.system", { values: { error: `${e}` } }));
        }
    }

    async function setupLanguages() {
        try {
            const downloaded = await invoke("get_languages");
            const unlisted = bundled.filter(language => !downloaded.some(({code}) => code === language.code));
            languages.set([...unlisted, ...downloaded]);
            await useLanguage(options.launcher.language ?? systemLocale);
        } catch (e) {
            console.error("Failed to set up languages:", e);
        }
    }

    onMount(async () => {
        await setupOptions();
        if (!options) {
            await handleUpdate();
            loading = false;
            return;
        }
        await Promise.all([handleUpdate(), setupClient(), checkSystem(), setupLanguages()]);
        loading = false;
    });
</script>

<WindowFrame>
    {#if updateProgress}
        <LoadingScreen progressState={updateProgress} />
    {:else if error}
        <ErrorScreen {error} />
    {:else if loading || !client}
        <LoadingScreen progressState={updateProgress} />
    {:else if client && !client.is_secure && !allowNonSecure}
        <NonSecureConnectionScreen
            on:allowNonSecure={() => {
                allowNonSecure = true;
            }}
            on:cancel={async () => {
                await exit(0);
            }}
        />
    {:else if options}
        {#if options.start.account}
            <MainScreen {client} bind:options bind:error />
        {:else}
            <LoginScreen bind:options />
        {/if}
    {/if}
</WindowFrame>
