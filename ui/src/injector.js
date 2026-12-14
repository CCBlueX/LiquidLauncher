import "./app.css";
import "./i18n.js";
import Injector from "./lib/injector/Injector.svelte";

const app = new Injector({
    target: document.getElementById("app")
});

export default app;
