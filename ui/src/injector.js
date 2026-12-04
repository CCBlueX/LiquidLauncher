import "./app.css";
import Injector from "./lib/injector/Injector.svelte";

const app = new Injector({
    target: document.getElementById("app")
});

export default app;
