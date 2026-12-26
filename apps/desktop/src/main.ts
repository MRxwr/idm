import { mount } from "svelte";
import App from "./App.svelte";
import Drop from "./Drop.svelte";
import "./app.css";
// The floating box loads the same page with `#drop`.
mount(location.hash === "#drop" ? Drop : App, { target: document.getElementById("app")! });
