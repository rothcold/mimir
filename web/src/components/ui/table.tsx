import type { ComponentProps } from "react";
export function Table(props: ComponentProps<"table">) {
	return (
		<div data-slot="table-container" className="table-wrap">
			<table data-slot="table" {...props} />
		</div>
	);
}
