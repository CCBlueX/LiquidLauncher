<script>
    import TitleBar from "../common/TitleBar.svelte";
    import Logo from "../common/Logo.svelte";
    import StatusBar from "./statusbar/StatusBar.svelte";
    import TextStatus from "./statusbar/TextStatus.svelte";
    import ProgressStatus from "./statusbar/ProgressStatus.svelte";
    import Account from "./Account.svelte";
    import ButtonClose from "../common/ButtonClose.svelte";
    import {_} from "svelte-i18n";

    export let account;
    export let accounts;
    export let accountsLocked;
    export let running;
    export let progressState;
</script>

<TitleBar>
    <Logo />
    <StatusBar>
        {#if !running}
            <TextStatus
                    text={$_("main.welcome", { values: { name: account?.name } })}
            />
        {:else}
            <ProgressStatus {...progressState} />
        {/if}
    </StatusBar>
    <Account
            {account}
            {accounts}
            locked={accountsLocked}
            on:showSettings
            on:addAccount
            on:switchAccount
            on:removeAccount
    />
    <ButtonClose />
</TitleBar>
