import { Avatar as Primitive } from "@base-ui/react/avatar";
export function Avatar(props: Primitive.Root.Props) {
	return <Primitive.Root data-slot="avatar" {...props} />;
}
export function AvatarImage(props: Primitive.Image.Props) {
	return <Primitive.Image data-slot="avatar-image" {...props} />;
}
export function AvatarFallback(props: Primitive.Fallback.Props) {
	return <Primitive.Fallback data-slot="avatar-fallback" {...props} />;
}
