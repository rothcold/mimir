import type * as React from "react";
import { clsx as cn } from "clsx";

function Input({ className, type, ...props }: React.ComponentProps<"input">) {
	return (
		<input
			type={type}
			data-slot="input"
			className={cn("ui-input", className)}
			{...props}
		/>
	);
}

export { Input };
