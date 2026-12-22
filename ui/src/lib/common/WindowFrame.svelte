<!-- Windows 11 rounds the window itself -->
<div class="window" class:rounded={!navigator.platform.startsWith("Win")}>
    <div class="drag-area" data-tauri-drag-region></div>
    <slot />
</div>

<style>
    .window {
        background-color: rgba(0, 0, 0, 0.6);
        width: 100vw;
        height: 100vh;
        padding: 32px;
        overflow: hidden;
    }

    /* Same radius as CORNER_RADIUS in backdrop.rs. Paint containment clips the fixed overlays too. */
    .window.rounded {
        border-radius: 8px;
        contain: paint;
    }

    /* Windows 11's window border, drawn above the overlays. */
    .window.rounded::after {
        content: "";
        position: fixed;
        inset: 0;
        border: 1px solid rgba(255, 255, 255, 0.1);
        border-radius: inherit;
        pointer-events: none;
        z-index: 1001;
    }

    .drag-area {
        position: fixed;
        top: 0;
        left: 0;
        /* Stops left of the account card, which has to stay clickable. */
        width: calc(100vw - 400px);
        height: 100px;
        z-index: 100;
    }

    @media (prefers-color-scheme: light) {
        .window {
            background-color: rgba(0, 0, 0, 0.8);
        }
    }
</style>
