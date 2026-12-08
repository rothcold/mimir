import type * as React from "react";
import { clsx as cn } from "clsx";

import { Root as Slot } from "@radix-ui/react-slot";

function Card({
	className,
	asChild,
	...props
}: React.ComponentProps<"div"> & { asChild?: boolean }) {
	const Comp = asChild ? Slot : "div";
	return (
		<Comp data-slot="card" className={cn("ui-card", className)} {...props} />
	);
}

export { Card };
