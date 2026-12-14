<script>
    import {_ as t} from "svelte-i18n";
    import qrcode from "qrcode-generator";
    import {createEventDispatcher, onDestroy} from "svelte";
    import {invoke} from "@tauri-apps/api/core";
    import {listen} from "@tauri-apps/api/event";
    import {openUrl} from "@tauri-apps/plugin-opener";
    import Tabs from "../settings/tab/Tabs.svelte";
    import ModalButton from "../login/loginmodal/ModalButton.svelte";
    import ModalInput from "../login/loginmodal/ModalInput.svelte";
    import ButtonCopyClipboard from "../common/ButtonCopyClipboard.svelte";
    import RippleLoader from "../common/RippleLoader.svelte";

    export let options;
    export let offline = true;

    const dispatch = createEventDispatcher();

    const types = offline ? ["Microsoft", "Offline", "Session"] : ["Microsoft", "Session"];
    let type = "Microsoft";
    // "form" | "webview" | "deviceCode" | "noMinecraft"
    let view = "form";
    let deviceCode = null;
    let pending = false;
    let error = null;
    let username = "";
    let token = "";

    // Rust cannot stop a sign-in. A cancelled one runs on and its result is dropped.
    let attempt = 0;

    $: deviceCodeQr = deviceCode ? buildQrSvg(deviceCode.directVerificationUri) : null;

    function buildQrSvg(text) {
        const qr = qrcode(0, "M");
        qr.addData(text);
        qr.make();
        return qr.createSvgTag({cellSize: 4, margin: 0, alt: $t("login.qrAlt")});
    }

    async function add(command, args, waitingView = "form") {
        const current = ++attempt;
        view = waitingView;
        pending = true;
        error = null;

        try {
            const account = await invoke(command, {options, ...args});
            if (current !== attempt) return;

            pending = false;
            options.start.account = account;
            await options.store();
            dispatch("added");
        } catch (e) {
            if (current !== attempt) return;

            pending = false;
            if (e === "no_minecraft") {
                view = "noMinecraft";
            } else {
                view = "form";
                error = `${e}`;
            }
        }
    }

    async function randomName() {
        const {uniqueNamesGenerator, adjectives, animals, NumberDictionary} = await import("unique-names-generator");
        const dictionaries = [adjectives, animals, NumberDictionary.generate({length: 2})];
        // Some dictionary words are too long for a Minecraft name.
        let name;
        do {
            name = uniqueNamesGenerator({dictionaries, separator: "", style: "capital"});
        } while (!/^\w{1,16}$/.test(name));
        username = name;
    }

    function cancel() {
        attempt++;
        pending = false;
        view = "form";
    }

    function signInWithBrowser() {
        deviceCode = null;
        add("add_microsoft_device_code", {}, "deviceCode");
    }

    function openSignInPage() {
        openUrl(deviceCode.directVerificationUri).catch(console.error);
    }

    const deviceCodeListener = listen("microsoft_device_code", ({payload}) => {
        if (view !== "deviceCode") return;
        deviceCode = payload;
        openSignInPage();
    });

    onDestroy(() => {
        attempt++;
        deviceCodeListener.then(unlisten => unlisten());
    });
</script>

<div class="sign-in">
    {#if view === "webview"}
        <p class="hint">{$t("login.finishInPopup")}</p>
        <RippleLoader size={60} />
        <ModalButton text={$t("common.cancel")} primary={false} on:click={cancel} />
    {:else if view === "deviceCode"}
        {#if deviceCode}
            <p class="hint">{$t("account.browser")}</p>
            <div class="code">
                <span>{deviceCode.userCode}</span>
                <ButtonCopyClipboard iconOnly text={$t("common.copyToClipboard")} textToCopy={deviceCode.userCode} />
            </div>
            <p class="hint">
                {$t("account.enterCode")}
                <button class="link" type="button" on:click={openSignInPage}>{deviceCode.verificationUri.replace("https://", "")}</button>.
            </p>
            <div class="qr-row">
                <div class="qr-code">{@html deviceCodeQr}</div>
                <div class="qr-copy">
                    <span class="qr-copy-title">{$t("login.scanTitle")}</span>
                    <span class="qr-copy-desc">{$t("login.scanDescription")}</span>
                </div>
            </div>
        {:else}
            <p class="hint">{$t("login.requestingCode")}</p>
        {/if}
        <RippleLoader size={60} />
        <ModalButton text={$t("common.cancel")} primary={false} on:click={cancel} />
    {:else if view === "noMinecraft"}
        <p class="hint">{$t("account.missingGame")}</p>
        <ModalButton text={$t("account.buyGame")} primary on:click={() => openUrl("https://www.minecraft.net/store/minecraft-java-bedrock-edition-pc")} />
        <ModalButton text={$t("account.another")} primary={false} on:click={cancel} />
    {:else}
        <Tabs tabs={types} label={tab => tab === "Microsoft" ? tab : $t(`account.${tab.toLowerCase()}`)} bind:activeTab={type} />

        {#if type === "Microsoft"}
            <p class="hint">{$t("account.owner")}</p>
            <ModalButton text={$t("account.withMicrosoft")} primary on:click={() => add("add_microsoft_webview", {}, "webview")} />
            <ModalButton text={$t("account.withBrowser")} primary={false} on:click={signInWithBrowser} />
        {:else if type === "Offline"}
            <p class="hint">{$t("account.offlineHint")}</p>
            <div class="username">
                <ModalInput
                        icon="person"
                        placeholder={$t("login.username")}
                        characterLimit={16}
                        bind:value={username}
                        on:keydown={e => e.key === "Enter" && add("add_offline", {username})}
                />
                <button class="random" type="button" title={$t("account.random")} aria-label={$t("account.random")} on:click={randomName}>
                    <img src="img/icon/icon-random.svg" alt="">
                </button>
            </div>
            <ModalButton text={$t("account.add")} primary disabled={pending} on:click={() => add("add_offline", {username})} />
        {:else}
            <p class="hint">{$t("account.sessionHint")}</p>
            <ModalInput
                    icon="lock"
                    placeholder={$t("account.token")}
                    password
                    bind:value={token}
                    on:keydown={e => e.key === "Enter" && add("add_session", {token})}
            />
            <ModalButton text={$t("account.add")} primary disabled={pending} on:click={() => add("add_session", {token})} />
        {/if}

        {#if error}
            <p class="hint error" role="alert">{error}</p>
        {/if}
    {/if}
</div>

<style>
    .qr-row {
        display: flex;
        align-items: center;
        column-gap: 14px;
    }

    .qr-code {
        flex: none;
        width: 84px;
        height: 84px;
        padding: 7px;
        border-radius: 8px;
        background: white;
        line-height: 0;
    }

    .qr-code :global(svg) {
        display: block;
        width: 100%;
        height: 100%;
    }

    .qr-copy {
        display: flex;
        flex-direction: column;
        row-gap: 6px;
    }

    .qr-copy-title {
        color: rgba(255, 255, 255, .85);
        font-size: 12px;
        font-weight: 700;
    }

    .qr-copy-desc {
        color: rgba(255, 255, 255, .5);
        font-size: 12px;
    }

    .sign-in {
        display: flex;
        flex-direction: column;
        row-gap: 15px;
    }

    .sign-in :global(.tabs) {
        margin-bottom: 0;
    }

    .hint {
        color: rgba(255, 255, 255, .5);
        font-size: 12px;
        line-height: 1.4;
        text-align: center;
    }

    .hint.error {
        color: #FE4C2E;
        word-break: break-word;
    }

    .link {
        padding: 0;
        border: none;
        background: none;
        color: #4677FF;
        font: inherit;
        font-weight: 600;
        text-decoration: underline;
        cursor: pointer;
    }

    .code {
        display: flex;
        align-items: center;
        justify-content: space-between;
        height: 54px;
        padding: 0 12px 0 16px;
        border-radius: 6px;
        background-color: rgba(255, 255, 255, .06);
        color: white;
        font-size: 21px;
        font-weight: 600;
        letter-spacing: 3px;
        user-select: text;
    }

    .username {
        position: relative;
    }

    .random {
        position: absolute;
        top: 50%;
        right: 16px;
        transform: translateY(-50%);
        display: flex;
        padding: 0;
        border: none;
        background: none;
        cursor: pointer;
    }

    .random img {
        height: 18px;
    }

    .link:focus-visible,
    .random:focus-visible {
        outline: solid 2px white;
        outline-offset: 2px;
    }
</style>
