import type { KnowledgeView } from "../components/knowledge-pane.tsx";
import { pathProblem } from "./paths.ts";

export function knowledgeHash(view: KnowledgeView) {
	if (view.name === "libraries") return "knowledge";
	const parts: string[] = ["knowledge", view.name];
	if ("library" in view) parts.push(view.library);
	if ("id" in view) parts.push(view.id);
	if (view.name === "file") parts.push(view.path);
	if (view.name === "new") parts.push(view.directory);
	return parts.map(encodeURIComponent).join("/");
}

export function knowledgeRoute(hash: string): KnowledgeView {
	const home = { name: "libraries" } as const;
	let parts: string[];
	try {
		parts = hash.split("/").map(decodeURIComponent);
	} catch {
		return home;
	}
	const [root, name, id, path] = parts;
	if (root !== "knowledge") return home;
	if (name === "pending" && parts.length === 2) return { name };
	if (!id || id.includes("\0")) return home;
	if (parts.length === 3) {
		if (name === "proposal" || name === "conflict") return { name, id };
		if (name === "browse" || name === "import") return { name, library: id };
	}
	if (parts.length === 4 && !path.includes("\0")) {
		if (name === "file" && !pathProblem(path))
			return { name, library: id, path };
		if (name === "new" && (!path || !pathProblem(path)))
			return { name, library: id, directory: path };
	}
	return home;
}
