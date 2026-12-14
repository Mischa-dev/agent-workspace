/** If the name has to shorten, keep the file type visible. */
export function FileName({ name }: { name: string }) {
  const suffix = name.length > 14 ? name.match(/\.[a-z0-9]{1,8}$/i)?.[0] : undefined
  return (
    <span className="aw-file__name">
      <span>{suffix ? name.slice(0, -suffix.length) : name}</span>{suffix}
    </span>
  )
}
