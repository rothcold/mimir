export function foreground() {
	return (
		document.visibilityState === "visible" &&
		document.hasFocus() &&
		!document.querySelector("dialog[open]")
	);
}
