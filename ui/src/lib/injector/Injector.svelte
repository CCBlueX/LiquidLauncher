<script>
    import {invoke} from "@tauri-apps/api/core";
    import {listen} from "@tauri-apps/api/event";
    import {exit} from "@tauri-apps/plugin-process";
    import {onMount} from "svelte";
    import WindowFrame from "../common/WindowFrame.svelte";
    import VerticalFlexWrapper from "../common/VerticalFlexWrapper.svelte";
    import TitleBar from "../common/TitleBar.svelte";
    import Logo from "../common/Logo.svelte";
    import ButtonClose from "../common/ButtonClose.svelte";
    import SettingsContainer from "../settings/SettingsContainer.svelte";
    import StatusBar from "../main/statusbar/StatusBar.svelte";
    import ProgressStatus from "../main/statusbar/ProgressStatus.svelte";
    import LoadingScreen from "../main/LoadingScreen.svelte";
    import ErrorScreen from "../main/ErrorScreen.svelte";
    import NonSecureConnectionScreen from "../main/NonSecureConnectionScreen.svelte";
    import LaunchArea from "../main/LaunchArea.svelte";
    import ClientLog from "../main/log/ClientLog.svelte";
    import PremiumSettings from "../main/settings/PremiumSettings.svelte";
    import ClientSettings from "../main/settings/ClientSettings.svelte";
    import Tabs from "../settings/tab/Tabs.svelte";
    import ButtonSetting from "../settings/ButtonSetting.svelte";

    let options = null;
    let client = null;
    let clientAccount = null;
    let error = null;
    let allowNonSecure = false;
    let settingsShown = false;
    let settingsTab = "Client";

    let build = null;
    let instances = [];
    let instance = null;
    let loading = false;
    $: busy = loading || instances.some(listed => listed.state === "attaching");

    let logs = {};
    let logShown = null;
    let progressState = {max: 0, value: 0, text: "", speed: 0};

    async function setup() {
        try {
            options = await invoke("get_options");
            client = await invoke("setup_client", {sessionToken: options.launcher.sessionToken});
            clientAccount = await invoke("client_account", {client, options}).catch(() => null);
            await updateBuild();
        } catch (e) {
            error = {message: "Failed to establish connection with LiquidBounce API", error: e};
            return;
        }
        await refreshInstances();
    }

    async function updateBuild() {
        let found = await invoke("request_build", {client, options});
        if (!found) {
            options.version.buildId = -1;
            found = await invoke("request_build", {client, options});
        }
        const changelog = await invoke("fetch_changelog", {client, buildId: found.buildId});
        build = {...found, dateDay: new Date(found.date).toLocaleDateString(), changelog: changelog.changelog};
    }

    async function clearData() {
        try {
            await invoke("clear_data");
            alert("Downloads cleared.");
        } catch (e) {
            alert(`${e}`);
        }
    }

    async function refreshInstances() {
        try {
            instances = (await invoke("list_instances", {options})).filter(listed => listed.pid);
        } catch (e) {
            console.error("Failed to list the running instances:", e);
            return;
        }
        instance = instances.find(listed => instance && listed.pid === instance.pid)
            ?? (instances.length === 1 && instances[0].state !== "blocked" ? instances[0] : null);
    }

    $: if (client && options) invoke("store_options", {options}).catch(e => console.error("Failed to store the options:", e));

    async function load() {
        if (busy || !instance) return;
        try {
            loading = true;
            progressState = {max: 0, value: 0, text: "Loading LiquidBounce into the game...", speed: 0};
            const id = await invoke("load_client", {client, buildId: build.buildId, options, mods: [], pid: instance.pid});
            await refreshInstances();
            instance = instances.find(listed => listed.id === id) ?? instance;
        } catch (e) {
            logs[0] = [`Failed to load LiquidBounce: ${e}`];
            logShown = 0;
        } finally {
            loading = false;
        }
    }

    function hideLog() {
        if (!instances.some(listed => listed.id === logShown)) delete logs[logShown];
        logShown = null;
    }

    listen("process-output", event => {
        const {id, line} = event.payload;
        logs[id] = [...(logs[id] ?? []), line];
    });

    listen("progress-update", event => {
        const {type, value} = event.payload;
        const key = {max: "max", progress: "value", label: "text", speed: "speed"}[type];
        if (key) progressState[key] = value;
    });

    listen("client-exited", refreshInstances);
    listen("client-error", event => logShown = event.payload.id);

    onMount(() => {
        setup();
        const timer = setInterval(() => document.hidden || !client || refreshInstances(), 3000);
        return () => clearInterval(timer);
    });
</script>

<WindowFrame>
    {#if error}
        <ErrorScreen {error} />
    {:else if !client}
        <LoadingScreen />
    {:else if !client.is_secure && !allowNonSecure}
        <NonSecureConnectionScreen on:allowNonSecure={() => allowNonSecure = true} on:cancel={() => exit(0)} />
    {:else}
        {#if logShown !== null}
            <ClientLog messages={logs[logShown] ?? []} on:hideClientLog={hideLog} />
        {/if}

        {#if settingsShown}
            <SettingsContainer title="Settings" fill={settingsTab === "Client"} on:hideSettings={() => settingsShown = false}>
                <Tabs tabs={["Client", "Account", "Files"]} bind:activeTab={settingsTab} slot="tabs" />

                {#if settingsTab === "Client"}
                    <ClientSettings
                            {client}
                            bind:options
                            versionState={{currentBuild: build}}
                            mods={false}
                            on:updateData={() => updateBuild().catch(e => alert(`${e}`))}
                    />
                {:else if settingsTab === "Account"}
                    <PremiumSettings {client} bind:options bind:clientAccount />
                {:else}
                    <ButtonSetting text="Open LiquidBounce Folder" color="#4677FF" on:click={() => invoke("open_folder", {options}).catch(e => alert(`${e}`))} />
                    <ButtonSetting text="Clear Downloads" color="#B83529" on:click={clearData} />
                {/if}
            </SettingsContainer>
        {/if}

        <VerticalFlexWrapper blur={logShown !== null || settingsShown}>
            <TitleBar>
                <Logo />
                <div class="buttons">
                    <button class="button-account" type="button" on:click={() => settingsShown = true}>
                        <img src="img/icon/icon-cog.svg" alt="Settings">
                    </button>
                    <ButtonClose />
                </div>
            </TitleBar>

            <div class="content">
                {#if busy || instances.some(listed => listed.state === "detaching")}
                    <div class="status">
                        <StatusBar>
                            <ProgressStatus {...progressState} />
                        </StatusBar>
                    </div>
                {/if}
                <LaunchArea
                        versionInfo={{
                            bannerUrl: "img/banner.png",
                            title: build ? `LiquidBounce v${build.lbVersion}` : "Loading...",
                            date: build?.dateDay || "Loading...",
                            description: build?.changelog || "Loading..."
                        }}
                        mcVersion={build?.mcVersion || "Loading..."}
                        lbVersion={build?.lbVersion || "Loading..."}
                        canLaunch={!!build && !!instance && !busy}
                        canStart={false}
                        {instances}
                        bind:instance
                        on:showClientLog={() => logShown = instance.id}
                        on:launch={load}
                        on:terminate={() => invoke("terminate", {id: instance.id})}
                />
            </div>
        </VerticalFlexWrapper>
    {/if}
</WindowFrame>

<style>
    .content {
        display: flex;
        flex-direction: column;
        row-gap: 20px;
        flex: 1;
        min-height: 0;
    }

    .content > :global(.launch-area) {
        flex: 1;
        min-height: 0;
    }

    .content :global(.instances) {
        max-height: 30vh;
    }

    .buttons {
        display: flex;
        align-items: center;
        gap: 16px;
    }

    .button-account {
        display: flex;
        background: none;
        border: none;
        cursor: pointer;
    }

    .status {
        display: flex;
    }

    .status :global(.status-bar) {
        margin: 0;
    }
</style>
