import { Command as Primitive } from "cmdk";
import type { ComponentProps } from "react";
export function Command(props: ComponentProps<typeof Primitive>) {
	return <Primitive data-slot="command" {...props} />;
}
export function CommandList(props: ComponentProps<typeof Primitive.List>) {
	return <Primitive.List data-slot="command-list" {...props} />;
}
export function CommandItem(props: ComponentProps<typeof Primitive.Item>) {
	return <Primitive.Item data-slot="command-item" {...props} />;
}
