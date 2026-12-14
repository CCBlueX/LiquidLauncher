<script>
    import { createEventDispatcher } from "svelte";
    import ButtonLaunchArea from "./ButtonLaunchArea.svelte";
    import Instances from "./Instances.svelte";
    import { _ } from "svelte-i18n";

    export let versionInfo;
    export let mcVersion;
    export let lbVersion;
    export let instances = [];
    export let instance = null;
    export let canLaunch = true;
    export let canStart = true;

    $: isAttached = ["attaching", "attached", "detaching"].includes(instance?.state);

    const dispatch = createEventDispatcher();

    function parseChangelog(text) {
        text = text.replaceAll("[a]", "&bull;");
        text = text.replaceAll("[i]", "&bull;");
        text = text.replaceAll("[b]", "&bull;");
        text = text.replaceAll("[r]", "&bull;");

        return text;
    }
</script>

<div class="launch-area">
    <div class="version-info">
        <div class="banner" style="background-image: linear-gradient(to bottom, transparent, #4677ffc5), url({versionInfo.bannerUrl});">
            <div class="title">{versionInfo.title}</div>
            <div class="date">{versionInfo.date}</div>
        </div>
    </div>

    <pre class="description">
        {@html parseChangelog(versionInfo.description)}
    </pre>

    <div class="instances">
        <Instances {instances} {lbVersion} {mcVersion} {canStart} bind:instance on:showVersionSelect />
    </div>

    {#if instance?.id}
        <div class="running-button-wrapper">
            <ButtonLaunchArea
                    text={$_(isAttached ? "launch.detach" : "launch.terminate")}
                    active={true}
                    disabled={instance.state === "detaching"}
                    on:click={() => dispatch("terminate")}
            />
            <ButtonLaunchArea text={$_("launch.log")} active={false} on:click={() => dispatch("showClientLog")} />
        </div>
    {:else}
        <ButtonLaunchArea
                text={$_(instance || !canStart ? "launch.attach" : "launch.launch")}
                active={false}
                disabled={!canLaunch || !!instance?.unsupported}
                on:click={() => dispatch("launch")}
        />
    {/if}
</div>

<style>
    .launch-area {
        flex-direction: column;
        display: flex;
        row-gap: 20px;
        max-height: 100%;
        overflow: hidden;
    }

    .version-info .banner {
        border-radius: 12px;
        height: 100px;
        background-size: cover;
        overflow: hidden;
        position: relative;
        display: flex;
        align-items: flex-end;
    }

    .version-info .banner .title {
        font-weight: 800;
        color: white;
        font-size: 18px;
        margin: 10px 20px;
    }

    .version-info .date {
        font-size: 12px;
        padding: 5px 12px;
        background-color: rgba(0, 0, 0, .58);
        color: white;
        border-radius: 4px;
        position: absolute;
        top: 8px;
        right: 8px;
    }

    .description {
        flex: 1;
        min-height: 64px;
        font-size: 12px;
        color: rgba(255, 255, 255, .5);
        overflow: auto;
        white-space: pre-line;
        font-family: "Inter", sans-serif;
        font-weight: 400;
        font-size: 12px;
        overflow-x: hidden;
    }

    .instances {
        max-height: 45vh;
        overflow-y: auto;
        padding-inline-end: 8px;
        scrollbar-gutter: stable;
    }

    .running-button-wrapper {
        display: grid;
        grid-template-columns: 1fr max-content;
        column-gap: 10px;
    }
</style>
