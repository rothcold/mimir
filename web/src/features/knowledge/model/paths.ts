export const baseName = (path: string) => path.slice(path.lastIndexOf("/") + 1);
export const parentPath = (path: string) =>
	path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
export const joinPath = (directory: string, name: string) =>
	directory ? `${directory}/${name}` : name;

/** A light check before sending; the server applies the full D4 path rules. */
export function pathProblem(path: string) {
	if (!path) return "Enter a file path.";
	if (path.startsWith("/") || path.endsWith("/"))
		return "Use a relative path to a file, such as notes/plan.md.";
	if (path.split("/").some((part) => !part || part === "." || part === ".."))
		return "Remove empty, . or .. folder names from the path.";
	return undefined;
}
