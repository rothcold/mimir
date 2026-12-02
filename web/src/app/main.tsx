import { createRoot } from "react-dom/client";
import { takeGitHubCallback } from "../features/auth/index.ts";
import { App } from "./app.tsx";
import "../assets/app.css";

const callback = takeGitHubCallback();
const root = document.getElementById("root");
if (root) createRoot(root).render(<App callback={callback} />);
