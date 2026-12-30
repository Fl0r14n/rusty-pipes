export const ColorMark = ({ colors }: { colors: string[] }) => (
  <span className="mt-1.5 flex shrink-0 gap-1 self-start">
    {colors.map(color => (
      <span key={color} className="size-3 rounded-xs" style={{ backgroundColor: color }} />
    ))}
  </span>
)
