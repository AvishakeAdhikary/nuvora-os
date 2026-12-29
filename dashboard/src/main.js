import { createApp } from "vue";
import App from "./App.vue";
import router from "./router.js";
import "./style.css";

const app = createApp(App).use(router);
for (const n of ["Panel", "Meter", "Line", "Modal", "Mark", "Limit"]) app.component(n, (await import(`./ui/${n}.vue`)).default);
app.mount("#app");
