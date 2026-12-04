import type * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { clsx as cn } from "clsx";
import { Root as Slot } from "@radix-ui/react-slot";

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
	...props
}: React.ComponentProps<"button"> &
	VariantProps<typeof buttonVariants> & {
		asChild?: boolean;
	}) {
	const Comp = asChild ? Slot : "button";

	return (
		<Comp
			data-slot="button"
			data-variant={variant}
			className={cn(buttonVariants({ variant, className }))}
			{...props}
		/>
	);
}

export { Button, buttonVariants };
