# Интеграция NexoraColor ↔ NexoraStudio

Документ фиксирует аудит и контракт, по которому NexoraColor обменивается цветом с **NexoraStudio**. Он нужен, чтобы любое изменение в редакторе можно было сверить с этим файлом, не перечитывая оба репозитория.

## Что проверено

| Что | Значение |
| --- | --- |
| Репозиторий редактора | `https://github.com/loukiz123-maker/NexoraStudio` (public) |
| Последняя ветка на момент аудита | `arena/e94b1e65-nexorastudio`, коммит `4ff3eb7540eeca30033ed7243a709ee489f76ca6` |
| Стабильная ветка | `main`, коммит `f679084f7bfc8d4c16602f62130296a739026d91` |
| Файлы редактора, задающие контракт | `src/media.rs` (модель проекта, `Clip`, `EffectPreset`, `apply_grade`, экспорт FFmpeg), `src/main.rs` (`Project`, миграции, запись/чтение), `src/user_settings.rs` (настройки, версия 2) |
| Версия файла проекта | 8 в последней ветке, принимаются 1…8; цветовые поля клипа не менялись с v1 |
| Цветовое пространство | 8-битный sRGB в превью, экспорт `yuv420p`; ACES/Log/линейного рабочего пространства нет |
| Канал обмена | файл, IPC нет; `.cube` редактор не поддерживает |

## Контракт цвета NexoraStudio (источник истины)

`Clip` (serde, `rename_all = "snake_case"`):

| Поле | Тип | Диапазон в UI |
| --- | --- | --- |
| `brightness` | `f64` | −1…1 |
| `contrast` | `f64` | 0…3 (1.0 — нейтрально) |
| `saturation` | `f64` | 0…3 (1.0 — нейтрально) |
| `lift`, `gamma`, `gain` | `[f64; 3]` | −1…1 на канал |
| `effect` | `EffectPreset` | `none`, `monochrome`, `warm_film`, `cool_tone`, `vintage`, `vignette`, `sharpen`, `soft_focus` |
| `effect_intensity` | `f64` | 0…1 (`serde(default)` = 1.0) |

Порядок `apply_grade` (эталон для паритета):

1. `(x - 0.5) * contrast + 0.5 + brightness`, ограничение в `0..1`;
2. насыщенность вокруг luma BT.709 (`0.2126 / 0.7152 / 0.0722`);
3. `x += lift[c] * (1 - luma) + gamma[c] * midtones + gain[c] * luma`,
   где `midtones = max(0, 1 - |2·luma - 1|)`;
4. `(x * 255).round() as u8`.

Цепочка FFmpeg: `eq=brightness=…:contrast=…:saturation=…`, затем `colorbalance=rs:gs:bs:rm:gm:bm:rh:gh:bh` (`lift → rs/gs/bs`, `gamma → rm/gm/bm`, `gain → rh/gh/bh`), затем фильтр эффекта.

## Карта изменённых файлов NexoraColor

| Файл | Роль | Совместимость |
| --- | --- | --- |
| `src/json.rs` | собственный строгий JSON (без крейтов): `parse`, `to_pretty`, `Value::{get, as_*}`, пределы глубины/размера | новый файл, заменяет ad-hoc разбор |
| `src/grade.rs` | модель грейда, `apply` (порядок стадий), `sanitized`, `clamp_finite`, sRGB↔linear, WB, уровни, JSON-контракт грейда | поля NexoraStudio-подмножества совпадают по смыслу и диапазонам |
| `src/autocolor.rs` | анализ (гистограммы, перцентили), режимы, `suggest`, `auto_grade` | использует только стадии, которые есть в NexoraStudio, — перенос остаётся осмысленным |
| `src/history.rs` | снимки состояния (`grade`, LUT, `lut_mix`) + undo/redo, лимит 128, дедупликация | новый |
| `src/nexora.rs` | зеркало контракта: `Effect`, `StudioGrade`, `transfer`, `document`, `from_document`, `grade_from_studio`, `contract_summary`, `save_new`, `transfer_summary` | читает/пишет только поля `Clip` |
| `src/preset.rs` | пресет `nexoracolor/preset` v2 + миграции v1/без схемы/слайдеров v0.1 | старые файлы читаются, `migrated_from` сообщает версию |
| `src/lib.rs` | `Image::{validate, preview, adjusted, graded}`, `Adjustments` (v0.1 API) | `adjusted` не изменён — старые пресеты и тесты воспроизводимы |
| `src/main.rs` | UI: 14 параметров (ползунок + поле), автоцвет, отмена/повтор, «До/После», пресеты, перенос в NexoraStudio, фоновые задачи | использует только `dlopen`-API из `src/gtk.rs` |
| `src/gtk.rs` | таблица символов GTK4 (+`gtk_editable_set_text`, `gtk_editable_set_width_chars`, `gtk_scale_set_digits`) | новые символы обязаны существовать в `libgtk-4.so.1` и в подмене |
| `tests/fixtures/mock_gtk.c` | сценарная подмена GTK (`NC_TEST_SCRIPT` и др.) | реальными остаются PNG, LUT, JSON, пиксели |
| `tests/common/mod.rs` | каркас интеграционных тестов (сборка подмены, запуск бинарника, лог, таймаут) | новый |
| `tests/gui_features.rs`, `tests/contract.rs` | сквозные и контрактные тесты | новые |

## Протокол передачи (наш формат)

Кнопка «Передать в NexoraStudio» пишет `*--studio-grade.json`:

```json
{
  "schema": "nexoracolor/nexorastudio-grade",
  "contract_version": 1,
  "target": { "application": "NexoraStudio", "package": "kadrix-studio",
              "branch": "…", "commit": "…", "project_version": 8,
              "color_space": "sRGB 8-bit preview, yuv420p export (no ACES/Log pipeline)" },
  "preset_name": "…",
  "studio_grade": { "brightness": …, "contrast": …, "saturation": …,
                    "lift": [r,g,b], "gamma": [r,g,b], "gain": [r,g,b],
                    "effect": "none", "effect_intensity": … },
  "ffmpeg_filter": "eq=…,colorbalance=…",
  "notes": ["…"],
  "nexoracolor_grade": { /* полный грейд NexoraColor, включая уровни и вибрацию */ }
}
```

Обратный импорт: `Preset::parse` принимает фрагмент цвета без схемы (объект с `lift/gamma/gain/effect/...`) как пресет и создаёт предупреждение о распознавании.

## Что переносится точно, что приблизительно, что теряется

| Стадия NexoraColor | В NexoraStudio | Статус |
| --- | --- | --- |
| контраст, насыщенность | `contrast`, `saturation` | точно |
| яркость | `brightness` | точно |
| тени / средние / света | прибавка к `lift` / `gamma` / `gain` | точно (та же формула с весами luma) |
| три колеса lift/gamma/gain | те же поля | точно |
| экспозиция (линейный свет) | сдвиг `brightness` (`2^EV − 1`) | приблизительно, попадает в `notes` |
| вибрация | половина в `saturation` | приблизительно |
| температура / тинт | канальные добавки в `gain` | приблизительно |
| уровни (чёрное/белое/гамма/выход) | — | потеряно, попадает в `notes` и в счётчик «потеряно: N» |
| LUT `.cube` | — | потеряно (редактор не умеет LUT) |

## Регрессионные риски

1. **Порядок стадий.** Паритет с `apply_grade` держится на том, что уровни/экспозиция/WB/вибрация нейтральны. Если в `grade::apply` переставить стадии, тест `shared_subset_matches_nexorastudio_exactly` обязан упасть.
2. **Формат пресета.** `lut_mix` переехал из `lut.intensity` в корень; старые файлы читаются, но обратная запись в старом виде не поддерживается и не нужна.
3. **Точность чисел.** Все числа в JSON округляются до 6 знаков (`round6`), иначе f32→f64 даёт «фантомные» предупреждения об ограничении при повторном чтении.
4. **`dlopen`-таблица.** Любой новый вызов GTK должен быть добавлен и в `src/gtk.rs`, и в `tests/fixtures/mock_gtk.c`; иначе приложение не запустится (символ не найден) или упадут тесты.
5. **Версия проекта NexoraStudio.** Поля цвета стабильны с v1 по v8, но при добавлении новых полей (`opacity`, `text_style`, `transition_kind`) наши документы их не содержат — это безопасно, у них есть `serde(default)`.
6. **Сохранение файлов.** Оба писателя (`Preset::save_new`, `nexora::save_new`) работают по принципу «только новый файл», отказываются писать через символическую ссылку и вызывают `sync_all`.

## Как проверить

```sh
cargo build --release --locked
cargo test --locked
cargo clippy --all-targets -- -D warnings
./target/release/nexoracolor --nexora-info     # печатает зафиксированный контракт
./target/release/nexoracolor --version
```
