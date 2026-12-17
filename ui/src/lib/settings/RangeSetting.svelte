<script>
    import { onMount } from "svelte";
    import noUiSlider from "nouislider";
    import "nouislider/dist/nouislider.min.css";
    import "./RangeSettingStyles.css";

    export let title;
    export let min;
    export let max;
    export let value;
    export let valueSuffix;
    export let step;

    let slider = null;
    let isEditing = false;
    let draft = "";

    let lastSliderMin = null;
    let lastSliderMax = null;
    let lastSliderStep = null;
    let lastSliderValue = null;

    function toFiniteNumber(candidate) {
        if (typeof candidate === "number") {
            return Number.isFinite(candidate) ? candidate : null;
        }
        if (typeof candidate === "string") {
            const trimmed = candidate.trim();
            if (trimmed === "") return null;
            const parsed = Number(trimmed);
            return Number.isFinite(parsed) ? parsed : null;
        }
        return null;
    }

    $: safeMin = toFiniteNumber(min) ?? 0;
    $: safeMax = Math.max(safeMin, toFiniteNumber(max) ?? safeMin);
    $: safeStep = (() => {
        const parsed = toFiniteNumber(step);
        return parsed !== null && parsed > 0 ? parsed : undefined;
    })();
    $: isFractional = safeStep !== undefined && !Number.isInteger(safeStep);
    $: safeValue = toFiniteNumber(value) ?? safeMin;

    $: if (!isEditing) {
        draft = String(safeValue);
    }

    function sanitizeDraft(raw) {
        if (!isFractional) {
            return raw.replace(/\D+/g, "");
        }
        const cleaned = raw.replace(/[^0-9.]/g, "");
        const dotIndex = cleaned.indexOf(".");
        if (dotIndex === -1) return cleaned;
        return (
            cleaned.slice(0, dotIndex + 1) +
            cleaned.slice(dotIndex + 1).replace(/\./g, "")
        );
    }

    function handleFocus() {
        isEditing = true;
    }

    function handleInput(e) {
        isEditing = true;
        const el = e.currentTarget;
        const raw = el.textContent ?? "";
        const sanitized = sanitizeDraft(raw);

        if (sanitized !== raw || el.children.length > 0) {
            const selection = window.getSelection();
            let caretOffset = sanitized.length;
            if (
                selection &&
                selection.rangeCount > 0 &&
                el.contains(selection.anchorNode)
            ) {
                const range = selection.getRangeAt(0);
                const preRange = range.cloneRange();
                preRange.selectNodeContents(el);
                preRange.setEnd(range.endContainer, range.endOffset);
                caretOffset = sanitizeDraft(preRange.toString()).length;
            }

            el.textContent = sanitized;
            draft = sanitized;

            if (selection && el.firstChild) {
                const newRange = document.createRange();
                const pos = Math.min(caretOffset, el.firstChild.textContent.length);
                newRange.setStart(el.firstChild, pos);
                newRange.collapse(true);
                selection.removeAllRanges();
                selection.addRange(newRange);
            }
        } else {
            draft = sanitized;
        }
    }

    function commitDraft() {
        const trimmed = draft.trim();
        const parsed = isFractional
            ? Number.parseFloat(trimmed)
            : Number.parseInt(trimmed, 10);

        if (trimmed !== "" && Number.isFinite(parsed) && slider?.noUiSlider) {
            slider.noUiSlider.set([parsed]);
            const sliderValue = toFiniteNumber(slider.noUiSlider.get());
            if (sliderValue !== null) {
                lastSliderValue = sliderValue;
                value = sliderValue;
            }
        }

        draft = String(toFiniteNumber(value) ?? safeMin);
    }

    function handleKeydown(e) {
        if (e.key === "Enter") {
            e.preventDefault();
            isEditing = false;
            commitDraft();
            e.currentTarget.blur();
        } else if (e.key === "Escape") {
            e.preventDefault();
            isEditing = false;
            draft = String(safeValue);
            e.currentTarget.blur();
        }
    }

    function handleBlur() {
        if (!isEditing) return;
        isEditing = false;
        commitDraft();
    }

    onMount(() => {
        lastSliderMin = safeMin;
        lastSliderMax = safeMax;
        lastSliderStep = safeStep;
        lastSliderValue = safeValue;

        noUiSlider.create(slider, {
            start: safeValue,
            connect: "lower",
            padding: [0, 0],
            range: {
                min: safeMin,
                max: safeMax,
            },
            ...(safeStep !== undefined ? { step: safeStep } : {}),
        });

        slider.noUiSlider.on("update", (values) => {
            const next = Number.parseFloat(values[0]);
            if (Number.isFinite(next)) {
                lastSliderValue = next;
                value = next;
                if (!isEditing) {
                    draft = String(next);
                }
            }
        });

        return () => {
            slider?.noUiSlider?.destroy();
        };
    });

    $: if (slider?.noUiSlider) {
        const rangeChanged =
            safeMin !== lastSliderMin ||
            safeMax !== lastSliderMax ||
            safeStep !== lastSliderStep;
        const valueChanged = safeValue !== lastSliderValue;

        if (rangeChanged) {
            lastSliderMin = safeMin;
            lastSliderMax = safeMax;
            lastSliderStep = safeStep;
            lastSliderValue = safeValue;
            slider.noUiSlider.updateOptions({
                start: safeValue,
                range: {
                    min: safeMin,
                    max: safeMax,
                },
                ...(safeStep !== undefined ? { step: safeStep } : {}),
            });
        } else if (valueChanged) {
            lastSliderValue = safeValue;
            slider.noUiSlider.set([safeValue]);
        }
    }
</script>

<div class="range-setting">
    <div class="title">{title}</div>
    <div class="value">
        <span
            class="input-value"
            contenteditable="true"
            role="textbox"
            tabindex="0"
            aria-label={`${title} value`}
            bind:textContent={draft}
            on:focus={handleFocus}
            on:input={handleInput}
            on:keydown={handleKeydown}
            on:blur={handleBlur}
        ></span>
        <span class="value-suffix">{valueSuffix}</span>
    </div>
    <div bind:this={slider} class="slider" />
</div>

<style>
    .range-setting {
        display: grid;
        grid-template-areas:
            "a b"
            "c c";
        grid-template-columns: 1fr 1fr;
        position: relative;
        min-height: 42px; /* Fix animation glitch */
    }

    .title {
        grid-area: a;
        color: white;
    }

    .slider {
        grid-area: c;
        width: 100%;
    }

    .value {
        grid-area: b;
        color: white;
        text-align: right;
    }

    .input-value {
        background-color: transparent;
        border: none;
        font-size: 16px;
        color: white;
        display: inline;
        width: min-content;
        font-family: "Inter", sans-serif;
        user-select: unset;
    }
</style>
