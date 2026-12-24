/** What is on the plate, as a list. */
import { DocumentDuplicateIcon, PlusIcon, TrashIcon } from '@heroicons/react/16/solid'
import { Button, Empty } from '../components/ui'
import { t } from '../text'
import { FilamentPick } from './filaments'
import { isOnPlate, type Meshes, type Part, type Plate, type PlateObject, withPart } from './plate'
import type { Selection } from './viewport'

export const partName = (object: PlateObject, part: Part) =>
  part.name ?? `${t.editor.kind[part.kind]} ${object.parts.indexOf(part) + 1}`

export function Objects({
  plate,
  meshes,
  selection,
  onSelect,
  onChange,
  onAdd,
  onDuplicate,
  onDelete,
  onMerge,
  onSeparate,
}: {
  plate: Plate
  meshes: Meshes
  selection: Selection
  onSelect: (selection: Selection) => void
  onChange: (object: PlateObject) => void
  /** Null adds an object, an object gets a part. */
  onAdd: (to: PlateObject | null) => void
  onDuplicate: () => void
  onDelete: () => void
  onMerge: () => void
  onSeparate: (object: PlateObject) => void
}) {
  const { objects, materials } = plate
  const count = selection.objects.length
  const only = count === 1 ? objects.find(({ id }) => id === selection.objects[0]) : undefined
  if (!objects.length) {
    return (
      <Empty
        title={t.editor.noObjects}
        text={t.editor.noObjectsText}
        action={
          <Button size="md" look="primary" icon={PlusIcon} onClick={() => onAdd(null)}>
            {t.editor.add}
          </Button>
        }
      />
    )
  }
  return (
    <section className="flex flex-col gap-3">
      <div className="flex items-center justify-between gap-2">
        <h2 className="type-label text-base sm:text-sm">{t.editor.objects}</h2>
        <Button icon={PlusIcon} onClick={() => onAdd(null)}>
          {t.editor.add}
        </Button>
      </div>
      <div className="divide-y divide-line rounded-lg bg-sheet inset-ring inset-ring-line">
        <ul role="list" className="flex flex-col gap-0.5 p-1">
          {objects.map((object) => {
            const isSelected = selection.objects.includes(object.id)
            return (
              <li key={object.id}>
                <Row
                  name={object.name}
                  note={isOnPlate(object, meshes) ? undefined : t.editor.outside}
                  isSelected={isSelected && selection.part === null}
                  onSelect={(isMore) =>
                    onSelect({
                      objects: !isMore
                        ? [object.id]
                        : isSelected
                          ? selection.objects.filter((id) => id !== object.id)
                          : [...selection.objects, object.id],
                      part: null,
                    })
                  }
                >
                  <FilamentPick
                    label={t.editor.filamentOf(object.name)}
                    materials={materials}
                    value={object.material}
                    onChange={(material) => onChange({ ...object, material: material ?? 0 })}
                  />
                </Row>
                {object === only && object.parts.length > 1 && (
                  <ul role="list" className="ml-4 flex flex-col border-l border-line pl-1">
                    {object.parts.map((part) => (
                      <PartRow
                        key={part.id}
                        name={partName(object, part)}
                        part={part}
                        plate={plate}
                        object={object}
                        isSelected={selection.part === part.id}
                        onSelect={() => onSelect({ objects: [object.id], part: part.id })}
                        onChange={(next) => onChange(withPart(object, part.id, () => next))}
                      />
                    ))}
                  </ul>
                )}
              </li>
            )
          })}
        </ul>
        {count > 0 && (
          <div className="flex flex-wrap gap-1 p-1">
            {selection.part === null && (
              <Button look="ghost" icon={DocumentDuplicateIcon} onClick={onDuplicate}>
                {t.editor.duplicate}
              </Button>
            )}
            <Button look="ghost" icon={TrashIcon} onClick={onDelete}>
              {t.editor.delete}
            </Button>
            {only && (
              <Button look="ghost" icon={PlusIcon} onClick={() => onAdd(only)}>
                {t.editor.addPart}
              </Button>
            )}
            {count > 1 && <Button look="ghost" onClick={onMerge}>{t.editor.merge}</Button>}
            {only && only.parts.filter(({ kind }) => kind === 'normal_part').length > 1 && (
              <Button look="ghost" onClick={() => onSeparate(only)}>{t.editor.separate}</Button>
            )}
          </div>
        )}
      </div>
    </section>
  )
}

function Row({
  name,
  note,
  isSelected,
  onSelect,
  children,
}: {
  name: string
  note?: string
  isSelected: boolean
  onSelect: (isMore: boolean) => void
  children?: React.ReactNode
}) {
  return (
    <div className={`flex items-center rounded-md ${isSelected ? 'bg-ink/10' : 'hover:bg-ink/5'}`}>
      <button
        type="button"
        aria-pressed={isSelected}
        onClick={(event) => onSelect(event.shiftKey || event.metaKey || event.ctrlKey)}
        className="flex min-h-12 min-w-0 flex-1 flex-col justify-center rounded-md px-2 py-1 text-left text-base/5 -outline-offset-2 sm:min-h-10 sm:text-sm/5"
      >
        <span className="wrap-anywhere">{name}</span>
        {note && <span className="text-fault">{note}</span>}
      </button>
      {children}
    </div>
  )
}

function PartRow({
  name,
  part,
  plate,
  object,
  isSelected,
  onSelect,
  onChange,
}: {
  name: string
  part: Part
  plate: Plate
  object: PlateObject
  isSelected: boolean
  onSelect: () => void
  onChange: (part: Part) => void
}) {
  return (
    <li>
      <Row name={name} isSelected={isSelected} onSelect={onSelect}>
        {part.kind === 'normal_part' ? (
          <FilamentPick
            label={t.editor.filamentOf(name)}
            materials={plate.materials}
            value={part.material}
            inherited={object.material}
            onChange={(material) => onChange({ ...part, material })}
          />
        ) : (
          <span className="px-2 text-base whitespace-nowrap text-soft sm:text-sm">{t.editor.kind[part.kind]}</span>
        )}
      </Row>
    </li>
  )
}
