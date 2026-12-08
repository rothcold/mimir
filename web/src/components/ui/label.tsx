import type { ComponentProps } from "react";
export function Label({
	htmlFor,
	children,
	...props
}: ComponentProps<"label">) {
	return (
		<label htmlFor={htmlFor} data-slot="label" {...props}>
			{children}
		</label>
	);
}
