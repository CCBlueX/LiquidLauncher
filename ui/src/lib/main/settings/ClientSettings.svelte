<script>
    import { createEventDispatcher, onDestroy, onMount, tick } from "svelte";
    import { invoke } from "@tauri-apps/api/core";
    import { listen } from "@tauri-apps/api/event";
    import { confirm } from "@tauri-apps/plugin-dialog";
    import { _, locale } from "svelte-i18n";
    import { shortDate } from "../../../i18n.js";
    import SettingWrapper from "../../settings/SettingWrapper.svelte";
    import IconButtonSetting from "../../settings/IconButtonSetting.svelte";
    import ButtonSetting from "../../settings/ButtonSetting.svelte";
    import ItemRow from "../../settings/ItemRow.svelte";
    import Message from "../../settings/Message.svelte";
    import RippleLoader from "../../common/RippleLoader.svelte";
    import Builds from "./client/Builds.svelte";
    import Mods from "./client/mods/Mods.svelte";
    import Modrinth from "./client/mods/Modrinth.svelte";
    import Browse from "./client/marketplace/Browse.svelte";
    import Detail from "./client/marketplace/Detail.svelte";

    export let client;
    export let options;
    export let versionState;
    export let mods = true;

    const dispatch = createEventDispatcher();

    // Sub-views replace the list. Detail returns to where it was opened, Browse keeps its search and
    // the list its scroll position.
    let view = { name: "list" };
    let query = "";
    let anchor;
    let listScroll = 0;

    async function show(next) {
        const scroller = anchor.parentElement;
        if (view.name === "list") {
            listScroll = scroller.scrollTop;
        }
        if (next.name === "browse" && view.name !== "detail") {
            query = "";
        }
        if (next.name === "list") {
            load();
        }
        view = next;
        await tick();
        scroller.scrollTop = next.name === "list" ? listScroll : 0;
    }

    function selectBuild(buildId) {
        options.version.buildId = buildId;
        dispatch("updateData");
        show({ name: "list" });
    }

    // The build that launches and the installed add-ons, themes and scripts, read from disk first and
    // then checked with the marketplace.
    let library = null;
    let error = null;
    let busy = null;
    let request = 0;

    async function load() {
        const current = ++request;
        try {
            for (const check of [false, true]) {
                const loaded = await invoke("get_marketplace_library", { client, options, check });
                if (current !== request) return;
                library = loaded;
                error = null;
            }
        } catch (e) {
            console.error("Failed to load the marketplace library:", e);
            if (current === request) error = `${e}`;
        }
    }

    // The main screen fetches the build again whenever the choice or the nightly builds change.
    let described;
    $: if (versionState.currentBuild !== described) {
        described = versionState.currentBuild;
        load();
    }

    async function act(row, command, args) {
        busy = row.id;
        try {
            await invoke(command, { client, options, itemId: row.id, ...args });
        } catch (e) {
            console.error(`Failed to run ${command}:`, e);
            alert(`${e}`);
        } finally {
            busy = null;
        }
        await load();
    }

    async function remove(row) {
        const question = row.neededBy.length && $_("marketplace.removeQuestion", {
            values: {
                name: row.name,
                count: row.neededBy.length,
                names: new Intl.ListFormat($locale, { type: "conjunction" }).format(row.neededBy)
            }
        });
        if (question && !await confirm(question)) {
            return;
        }
        await act(row, "remove_marketplace_item", {});
    }

    let unlisten;
    onMount(async () => {
        unlisten = await listen("client-exited", load);
    });
    onDestroy(() => unlisten?.());
</script>

<div class="anchor" bind:this={anchor}></div>

{#if view.name === "list"}
    {#if library}
        {@const { notice, selection } = library}
        {@const offline = notice.kind === "offline" ? $_("marketplace.offline", { values: { error: notice.error } }) : null}
        <SettingWrapper title={$_("settings.client.build")}>
            <ItemRow
                    icon="img/icon/icon-version-lb.png"
                    name={library.liquidbounce ? `LiquidBounce ${library.liquidbounce} · Minecraft ${library.minecraft}` : offline}
                    description={!selection ? null : selection.latest
                        ? $_(selection.release ? "builds.latestRelease" : "builds.latestNightly")
                        : `${$shortDate(selection.date)} · ${selection.commit}`}
                    on:open={() => show({ name: "builds" })}
            >
                {#if library.liquidbounce}
                    <span class="strong">{offline ?? (notice.kind === "restart" ? $_("marketplace.restart", { values: { count: notice.changes } }) : "")}</span>
                {/if}
                <svelte:fragment slot="side">
                    {#if notice.kind === "checking"}
                        <RippleLoader size={30} />
                    {:else if notice.kind === "offline"}
                        <ButtonSetting small text={$_("common.tryAgain")} on:click={load} />
                    {/if}
                </svelte:fragment>
            </ItemRow>
        </SettingWrapper>
    {:else if error}
        <SettingWrapper title={$_("settings.client.build")}>
            <Message title={error}>
                <ButtonSetting small text={$_("common.tryAgain")} on:click={load} />
            </Message>
        </SettingWrapper>
    {/if}

    {#if mods}
        <Mods {client} {options} {versionState} on:browse={() => show({ name: "modrinth" })} on:updateMods on:updateModStates />
    {/if}

    {#if library}
        {#each library.sections as section (section.type)}
            <SettingWrapper title={$_("marketplace.title", { values: { type: section.type } })} unbounded>
                <div slot="title-element">
                    <IconButtonSetting text={$_("common.browse")} icon="icon-plus" on:click={() => show({ name: "browse", section })} />
                </div>
                {#each section.items as row (row.id)}
                    <ItemRow
                            name={row.name}
                            removable={!row.removed && busy !== row.id}
                            dim={row.removed || !!row.notFor}
                            on:open={() => show({ name: "detail", id: row.id, from: view })}
                            on:remove={() => remove(row)}
                    >
                        {[row.version, row.notFor && $_("marketplace.notFor", { values: { version: row.notFor } })].filter(Boolean).join(" · ")}
                        <svelte:fragment slot="side">
                            {#if row.removed}
                                <ButtonSetting
                                        small
                                        text={$_("common.undo")}
                                        disabled={busy === row.id}
                                        on:click={() => act(row, "install_marketplace_item", { name: row.name, itemType: section.type })}
                                />
                            {/if}
                        </svelte:fragment>
                    </ItemRow>
                {:else}
                    <div class="empty">{$_("marketplace.empty", { values: { type: section.type } })}</div>
                {/each}
            </SettingWrapper>
        {/each}
    {/if}
{:else if view.name === "builds"}
    <Builds {client} {options} on:back={() => show({ name: "list" })} on:select={e => selectBuild(e.detail)} on:updateData />
{:else if view.name === "modrinth"}
    <Modrinth {client} {options} {versionState} on:back={() => show({ name: "list" })} on:updateMods />
{:else if view.name === "browse"}
    <Browse
            {client}
            {options}
            type={view.section.type}
            title={$_("marketplace.title", { values: { type: view.section.type } })}
            bind:query
            on:back={() => show({ name: "list" })}
            on:open={e => show({ name: "detail", id: e.detail, from: view })}
    />
{:else}
    {#key view.id}
        <Detail {client} {options} id={view.id} on:back={() => show(view.from)} />
    {/key}
{/if}

<style>
    .anchor {
        display: none;
    }

    .empty {
        font-size: 12px;
        color: rgba(255, 255, 255, .5);
    }

    .strong {
        color: white;
        white-space: normal;
        word-break: break-word;
    }
</style>
