import { Tooltip as Primitive } from "@base-ui/react/tooltip";
import type { ReactElement } from "react";
export function Tooltip({
	children,
	label,
}: {
	children: ReactElement;
	label: string;
}) {
	return (
		<Primitive.Root>
			<Primitive.Trigger render={children} />
			<Primitive.Portal>
				<Primitive.Positioner className="tooltip-positioner" sideOffset={6}>
					<Primitive.Popup data-slot="tooltip-content">{label}</Primitive.Popup>
				</Primitive.Positioner>
			</Primitive.Portal>
		</Primitive.Root>
	);
}
