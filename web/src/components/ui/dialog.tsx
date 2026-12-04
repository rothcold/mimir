import { Dialog as Primitive } from "@base-ui/react/dialog";
import { useEffect } from "react";

// Both registry components use the same modal primitive. A Sheet docks to an edge.
export function Dialog({
	open,
	onOpenChange,
	sheet,
	keepMounted,
	...props
}: Primitive.Popup.Props & {
	open: boolean;
	onOpenChange: (open: boolean) => void;
	sheet?: boolean;
	keepMounted?: boolean;
}) {
	useEffect(() => {
		if (!open) return;
		const close = () => onOpenChange(false);
		window.addEventListener("workspace:dismiss-modals", close);
		return () => window.removeEventListener("workspace:dismiss-modals", close);
	}, [open, onOpenChange]);
	return (
		<Primitive.Root open={open} onOpenChange={onOpenChange}>
			<Primitive.Portal keepMounted={keepMounted}>
				<Primitive.Backdrop data-slot="dialog-overlay" />
				<Primitive.Popup
					data-slot={sheet ? "sheet-content" : "dialog-content"}
					{...props}
				/>
			</Primitive.Portal>
		</Primitive.Root>
	);
}
