import type * as React from "react";
import { clsx as cn } from "clsx";

function Card({ className, ...props }: React.ComponentProps<"div">) {
	return (
		<div data-slot="card" className={cn("ui-card", className)} {...props} />
	);
}

export { Card };
