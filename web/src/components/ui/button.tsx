import type * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { clsx as cn } from "clsx";
import { Root as Slot } from "@radix-ui/react-slot";

import { Tooltip } from "./tooltip.tsx";

const buttonVariants = cva("ui-button", {
	variants: {
		variant: {
			default: "primary-action",
			outline: "outline-action",
			secondary: "secondary-action",
			destructive: "danger-action",
			ghost: "quiet",
		},
	},
	defaultVariants: { variant: "default" },
});

function Button({
	className,
	variant = "default",
	asChild = false,
	tooltip,
	...props
}: React.ComponentProps<"button"> &
	VariantProps<typeof buttonVariants> & {
		asChild?: boolean;
		tooltip?: string;
	}) {
	const Comp = asChild ? Slot : "button";

	const button = (
		<Comp
			data-slot="button"
			data-variant={variant}
			className={cn(buttonVariants({ variant, className }))}
			{...props}
		/>
	);
	return tooltip ? <Tooltip label={tooltip}>{button}</Tooltip> : button;
}

export { Button, buttonVariants };
