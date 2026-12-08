import type { ComponentProps } from "react";
export function Breadcrumb(props: ComponentProps<"nav">) {
	return <nav aria-label="Breadcrumb" data-slot="breadcrumb" {...props} />;
}
export function BreadcrumbList(props: ComponentProps<"ol">) {
	return <ol data-slot="breadcrumb-list" {...props} />;
}
export function BreadcrumbItem(props: ComponentProps<"li">) {
	return <li data-slot="breadcrumb-item" {...props} />;
}
