<script>
    import {_} from "svelte-i18n";
    import {invoke} from "@tauri-apps/api/core";
    import {listen} from "@tauri-apps/api/event";
    import {exit} from "@tauri-apps/plugin-process";
    import {onMount} from "svelte";
    import {pollInstances, selectedInstance} from "../main/instances.js";
    import {useLanguage} from "../../i18n.js";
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

    $: loadingText = $_("common.loading");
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
    let progressState = {max: 0, value: 0, label: null, speed: 0};

    async function setup() {
        try {
            options = await invoke("get_options");
            await useLanguage(options.launcher.language ?? navigator.language);
            client = await invoke("setup_client", {sessionToken: options.launcher.sessionToken});
            clientAccount = await invoke("client_account", {client, options}).catch(() => null);
            await updateBuild();
        } catch (e) {
            error = {message: $_("errors.api"), error: e};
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
            alert($_("injector.cleared"));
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
        instance = selectedInstance(instances, instance)
            ?? (instances.length === 1 && instances[0].state !== "blocked" ? instances[0] : null);
    }

    $: if (client && options) invoke("store_options", {options}).catch(e => console.error("Failed to store the options:", e));

    async function load() {
        if (busy || !instance) return;
        try {
            loading = true;
            progressState = {max: 0, value: 0, label: {key: "attachingClient"}, speed: 0};
            const id = await invoke("load_client", {client, buildId: build.buildId, options, mods: [], pid: instance.pid});
            await refreshInstances();
            instance = instances.find(listed => listed.id === id) ?? instance;
        } catch (e) {
            logs[0] = [{kind: "launcher", level: "ERROR", text: $_("main.attachFailed", {values: {error: `${e}`}})}];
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
        const key = {max: "max", progress: "value", label: "label", speed: "speed"}[type];
        if (key) progressState[key] = value;
    });

    listen("client-exited", refreshInstances);
    listen("client-error", event => logShown = event.payload.id);

    onMount(() => {
        setup();
        return pollInstances(() => client && refreshInstances());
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
            <SettingsContainer title={$_("common.settings")} fill={settingsTab === "Client"} on:hideSettings={() => settingsShown = false}>
                <Tabs tabs={["Client", "Account", "Files"]} label={tab => tab === "Client" ? $_("settings.tabs.client") : $_(`injector.${tab.toLowerCase()}`)} bind:activeTab={settingsTab} slot="tabs" />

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
                    <ButtonSetting text={$_("injector.openFolder")} color="#4677FF" on:click={() => invoke("open_folder", {options}).catch(e => alert(`${e}`))} />
                    <ButtonSetting text={$_("injector.clear")} color="#B83529" on:click={clearData} />
                {/if}
            </SettingsContainer>
        {/if}

        <VerticalFlexWrapper blur={logShown !== null || settingsShown}>
            <TitleBar>
                <Logo />
                <div class="buttons">
                    <button class="button-account" type="button" on:click={() => settingsShown = true}>
                        <img src="img/icon/icon-cog.svg" alt={$_("common.settings")}>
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
                            title: build ? `LiquidBounce v${build.lbVersion}` : loadingText,
                            date: build?.dateDay || loadingText,
                            description: build?.changelog || loadingText
                        }}
                        mcVersion={build?.mcVersion || loadingText}
                        lbVersion={build?.lbVersion || loadingText}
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
