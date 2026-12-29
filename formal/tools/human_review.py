"""Human review sessions, independently scoped judgements and reproducible freshness checks."""

import argparse
from collections import defaultdict
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import random
import re
import subprocess
import sys
import tomllib
import uuid

import verify

ROOT = Path(__file__).resolve().parents[2]
ASPECTS = ('intent', 'zip', 'specification', 'correspondence')
VERDICTS = ('agree', 'question', 'disagree', 'custom', 'unsure', 'skip')
MODES = ('overview', 'deep', 'scatter', 'gaps', 'stale', 'disagreements')
STANDARD_MODULES = {'Naturals', 'Integers', 'Reals', 'Sequences', 'FiniteSets', 'Bags',
                    'TLC', 'TLCExt', 'Json', 'IOUtils', 'Randomization', 'Toolbox', 'Strings'}


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, ensure_ascii=False,
                                    separators=(',', ':')).encode()).hexdigest()


def git(root, *args):
    return subprocess.check_output(['git', *args], cwd=root, encoding='utf-8').strip()


def safe_path(root, path):
    target = (root / path).resolve()
    if Path(path).is_absolute() or not target.is_relative_to(root.resolve()):
        raise ValueError(f'Path outside checkout: {path}')
    return target


def load_catalogue(root=ROOT):
    db = tomllib.loads((root / 'formal/properties.toml').read_text(encoding='utf-8'))
    rows = {}
    for kind in ('property', 'candidate'):
        for original in db.get(kind, []):
            row = dict(original, status='integrated' if kind == 'property' else 'candidate')
            if row['id'] in rows:
                raise ValueError(f"Duplicate property {row['id']}")
            assumptions = [db.get('assumption', {})[x] for x in row.get('rule', {}).get('assumes', [])]
            row['assumptions'] = assumptions + row.get('assumptions', [])
            rows[row['id']] = row
            for obligation in row.get('obligations', []):
                item = dict(obligation, status=row['status'], parent=row['id'])
                item.setdefault('origin', row.get('origin', ''))
                item.setdefault('assumptions', row['assumptions'])
                if item['id'] in rows:
                    raise ValueError(f"Duplicate obligation {item['id']}")
                rows[item['id']] = item
    return rows


def review_units(entry):
    units = [dict(property=entry['id'], aspect='intent', target='', title=entry['title'])]
    if entry.get('rule') and 'Draft ZIP' in entry.get('artifacts', {}):
        units.append(dict(property=entry['id'], aspect='zip', target=entry['rule']['id'], title=entry['title']))
    for statement in entry.get('human_review', {}).get('statements', []):
        units.append(dict(property=entry['id'], aspect='specification', target=statement,
                          title=entry['title']))
    for group in entry.get('correspondence', {}).values():
        for claim in group.get('claims', []):
            units.append(dict(property=entry['id'], aspect='correspondence', target=claim['id'],
                              title=claim['claim']))
    return units


def intent(entry):
    return {key: entry.get(key) for key in ('id', 'requirement', 'assumptions', 'depends_on',
                                           'prerequisites', 'rule', 'parent')}


def tla_closure(path, names, root, files, uncertain):
    """Follow referenced operators through EXTENDS. Unsupported module instances fail closed."""
    modules = {}
    todo = [path]
    while todo:
        current = todo.pop()
        key = current.relative_to(root).as_posix()
        if key in modules:
            continue
        source = current.read_text(encoding='utf-8')
        operators = verify.declarations(source)
        modules[key] = (source, operators)
        if re.search(r'\bINSTANCE\b', verify.uncomment(source)):
            files[key] = source
            uncertain.append(f'Module instances require manual dependency review: {key}')
        for extended in re.findall(r'^EXTENDS[ \t]+([^\n]+)', source, re.M):
            if extended.rstrip().endswith(','):
                files[key] = source
                uncertain.append(f'Multiline imports require manual dependency review: {key}')
            for name in re.findall(r'\b[A-Za-z_]\w*\b', extended):
                if name in STANDARD_MODULES:
                    continue
                choices = [current.parent / f'{name}.tla', root / 'formal/consensus/spec' / f'{name}.tla']
                found = next((p for p in choices if p.is_file()), None)
                if found is None:
                    matches = [p for folder in (root / 'formal', root / 'zebra-crosslink/peer-networking/formal')
                               if folder.exists() for p in folder.rglob(f'{name}.tla')]
                    found = matches[0] if len(matches) == 1 else None
                if found is None:
                    uncertain.append(f'Unresolved imported module {name} from {key}')
                else:
                    todo.append(found)
    symbols = defaultdict(list)
    for key, (source, operators) in modules.items():
        for name in operators:
            symbols[name].append(key)
    queue = list(names)
    seen = set()
    while queue:
        name = queue.pop()
        if name in seen:
            continue
        seen.add(name)
        owners = symbols.get(name, [])
        if not owners:
            uncertain.append(f'Unresolved TLA+ operator {name} in {path.relative_to(root).as_posix()}')
        if len(owners) > 1:
            uncertain.append(f'Ambiguous imported operator {name}')
        for owner in owners:
            source = modules[owner][0]
            code = verify.definition(source, name)[2]
            files[f'{owner}#{name}'] = code
            declaration_lines = [line for line in source.splitlines()
                                 if re.match(r'^(?:CONSTANTS?|VARIABLES?|RECURSIVE)\b', line)]
            files[f'{owner}#declarations'] = declaration_lines
            queue.extend((set(re.findall(r'\b\w+\b', verify.uncomment(code))) & symbols.keys()) - seen)


def fingerprint(entry, aspect, target='', root=ROOT):
    root = Path(root).resolve()
    valid = {(u['aspect'], u['target']) for u in review_units(entry)}
    if (aspect, target) not in valid:
        raise ValueError(f"Unknown review unit {entry['id']} / {aspect} / {target}")
    files, uncertain = {}, []
    supporting_files = set()
    payload = dict(version=1, aspect=aspect, target=target, intent=intent(entry))
    # A derived contract is conditional on the meaning of its named prerequisites.
    catalogue = load_catalogue(root)
    aliases = {name: item for item in catalogue.values()
               for name in [item['id'], *item.get('aliases', []), item.get('rule', {}).get('id', '')]
               if name}
    pending = list(entry.get('rule', {}).get('depends_on', []))
    pending += entry.get('depends_on', []) + entry.get('prerequisites', [])
    dependencies = {}
    while pending:
        name = pending.pop()
        if name in dependencies:
            continue
        if name not in aliases:
            uncertain.append(f'Unresolved prerequisite {name}')
            dependencies[name] = None
            continue
        dependency = aliases[name]
        dependencies[name] = intent(dependency)
        pending.extend(dependency.get('rule', {}).get('depends_on', []))
        pending.extend(dependency.get('depends_on', []) + dependency.get('prerequisites', []))
    payload['prerequisites'] = dependencies
    if aspect == 'zip':
        path = safe_path(root, entry['artifacts']['Draft ZIP'])
        lines = path.read_text(encoding='utf-8').splitlines()
        start = verify.draft_line(entry['rule']['id'], '\n'.join(lines)) - 1
        # Rule text continues through its paragraphs, up to the next rule or heading.
        stop = next((i for i in range(start + 1, len(lines))
                     if re.match(r'^(?:Rule \w+\.|\*\*\d+\.|#{1,6} )', lines[i])), len(lines))
        files[path.relative_to(root).as_posix() + '#' + target] = '\n'.join(lines[start:stop])
    elif aspect == 'specification':
        path = safe_path(root, entry['human_review']['spec'])
        if path.suffix == '.tla':
            tla_closure(path, [target], root, files, uncertain)
        else:
            files[path.relative_to(root).as_posix()] = path.read_text(encoding='utf-8')
            uncertain.append('Non-TLA+ dependencies need manual review')
    elif aspect == 'correspondence':
        group, claim = next((g, c) for g in entry['correspondence'].values()
                            for c in g['claims'] if c['id'] == target)
        payload['claim'] = claim
        payload['group'] = {k: v for k, v in group.items() if k != 'claims'}
        payload['evidence_scope'] = dict(proof=entry.get('proof'), limitation=entry.get('limitation'))
        refs = []
        for field in ('model', 'spec'):
            if field in group:
                refs.append((Path(entry['directory']) / group[field]).as_posix())
        refs.extend((Path(entry['directory']) / p).as_posix() for p in group.get('configs', []))
        for ref in claim.get('inspect', []):
            label = ref.partition('#')[0]
            if label not in entry['artifacts']:
                raise ValueError(f'Unknown artifact {label} in {target}')
            refs.append(entry['artifacts'][label])
        # Complete named files deliberately retain helpers, imports and surrounding probe code.
        for ref in sorted(set(refs)):
            path = safe_path(root, ref)
            if path.is_dir():
                uncertain.append(f'Directory artifact requires manual scope review: {ref}')
                continue
            files[ref] = path.read_text(encoding='utf-8')
            if path.suffix == '.tla':
                tla_closure(path, list(verify.declarations(path.read_text(encoding='utf-8'))), root, files, uncertain)
        for statement in entry.get('human_review', {}).get('statements', []):
            spec = fingerprint(entry, 'specification', statement, root)
            payload.setdefault('statements', {})[statement] = spec['digest']
            uncertain.extend(spec['uncertain'])
            supporting_files.update(spec['files'])
    payload['files'] = files
    return dict(digest=digest(payload), files=sorted(set(files) | supporting_files), uncertain=sorted(set(uncertain)))


def valid_reviewer(name):
    if not isinstance(name, str) or not re.fullmatch(r'[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?', name):
        raise ValueError('Reviewer must be a GitHub username')
    return name.lower()


def validate_session(session, entries):
    if session.get('version') != 1:
        raise ValueError('Unsupported human review format')
    valid_reviewer(session.get('reviewer'))
    if not re.fullmatch(r'[0-9a-f]{40}|[0-9a-f]{64}', session.get('revision', '')):
        raise ValueError('Review revision must be a complete Git commit ID')
    if session.get('origin') not in ('interactive', 'historical', 'imported'):
        raise ValueError('Unknown review origin')
    if session.get('mode') not in MODES:
        raise ValueError('Unknown review mode')
    for field in ('started', 'completed'):
        value = datetime.fromisoformat(session.get(field, '').replace('Z', '+00:00'))
        if value.utcoffset() is None:
            raise ValueError(f'{field} requires a timezone')
    if datetime.fromisoformat(session['completed'].replace('Z', '+00:00')) < datetime.fromisoformat(session['started'].replace('Z', '+00:00')):
        raise ValueError('Completion precedes session start')
    if not isinstance(session.get('review'), list) or not all(isinstance(r, dict) for r in session['review']):
        raise ValueError('Review rows must be a list of tables')
    seen = set()
    for row in session['review']:
        key = (row.get('property'), row.get('aspect'), row.get('target', ''))
        if key in seen:
            raise ValueError(f'Duplicate review unit {key}')
        seen.add(key)
        if row.get('verdict') not in VERDICTS:
            raise ValueError('Unknown review verdict')
        if row.get('aspect') not in ASPECTS or not isinstance(row.get('property'), str):
            raise ValueError('Invalid review unit')
        if not re.fullmatch(r'[0-9a-f]{64}', row.get('fingerprint', '')):
            raise ValueError('Missing unit fingerprint')
        question_fields = ('question_prompt', 'question_options', 'question_digest')
        if any(field in row for field in question_fields):
            if (not isinstance(row.get('question_id'), str)
                    or not isinstance(row.get('question_prompt'), str)
                    or not isinstance(row.get('question_options'), list)
                    or not all(isinstance(option, str) for option in row['question_options'])):
                raise ValueError('Question snapshot needs an ID, prompt and options')
            question = dict(id=row['question_id'], prompt=row['question_prompt'], options=row['question_options'])
            if row.get('question_digest') != digest(question):
                raise ValueError('Question snapshot digest differs from recorded prompt and options')
        if row['verdict'] == 'custom' and not row.get('answer', '').strip():
            raise ValueError('A custom answer needs text')
        if row['verdict'] in ('question', 'disagree') and not row.get('note', '').strip():
            raise ValueError('Questions and disagreements need a note')
        if session['origin'] == 'historical' and (row['aspect'] != 'intent' or not row.get('source')):
            raise ValueError('Historical credit requires explicit intent decision and source')
        # Removed or renamed units remain readable as stale historical records.
        if key[0] in entries and key[1] == 'intent' and key[2]:
            raise ValueError('Intent reviews cannot target a statement')
    return session


def load_reviews(root=ROOT):
    entries = load_catalogue(root)
    sessions = []
    cache = {}
    for path in sorted((root / 'reviews/human').glob('*/*.toml')):
        try:
            session = validate_session(tomllib.loads(path.read_text(encoding='utf-8')), entries)
            if valid_reviewer(path.parent.name) != valid_reviewer(session['reviewer']):
                raise ValueError('Reviewer differs from directory')
            session['file'] = path.relative_to(root).as_posix()
            for row in session.get('review', []):
                key = (row['property'], row['aspect'], row.get('target', ''))
                if key not in cache:
                    try:
                        cache[key] = fingerprint(entries[key[0]], key[1], key[2], root)
                    except (KeyError, ValueError, FileNotFoundError) as exc:
                        cache[key] = dict(digest=None, uncertain=[str(exc)], files=[])
                current = cache[key]
                row['freshness'] = ('stale' if current['digest'] != row['fingerprint'] else
                                    'recheck' if current['uncertain'] else 'current')
                row['freshness_notes'] = current['uncertain']
                row['current'] = row['freshness'] == 'current'
            sessions.append(session)
        except (ValueError, TypeError, KeyError, tomllib.TOMLDecodeError) as exc:
            raise ValueError(f'{path.relative_to(root).as_posix()}: {exc}') from exc
    return sessions


def review_summary(entries=None, root=ROOT):
    entries = load_catalogue(root) if entries is None else entries
    result = {key: {'aspects': {}} for key in entries}
    latest = {}
    for session in load_reviews(root):
        for row in session.get('review', []):
            if row['verdict'] == 'skip':
                continue  # Skipping a later session leaves an earlier judgement in effect.
            key = (session['reviewer'].lower(), row['property'], row['aspect'], row.get('target', ''))
            item = dict(row, reviewer=session['reviewer'], revision=session['revision'],
                        completed=session['completed'], origin=session['origin'], file=session['file'])
            if (key not in latest or datetime.fromisoformat(latest[key]['completed'])
                    < datetime.fromisoformat(item['completed'])):
                latest[key] = item
    for row in latest.values():
        key = row['property']
        bucket = result.setdefault(key, {'aspects': {}})['aspects'].setdefault(
            row['aspect'], dict(count=0, reviewers=[], agree=0, disagree=0, question=0,
                               custom=0, unsure=0, skip=0, stale=0, recheck=0, rows=[], stale_rows=[]))
        bucket['rows'].append(row)
        bucket[row['verdict']] += 1
        if row['freshness'] != 'current':
            bucket[row['freshness']] += 1
            bucket['stale_rows'].append(row)
        elif row['verdict'] in ('agree', 'disagree', 'question', 'custom'):
            bucket['reviewers'].append(row['reviewer'].lower())
    for value in result.values():
        for bucket in value['aspects'].values():
            bucket['reviewers'] = sorted(set(bucket['reviewers']))
            bucket['count'] = len(bucket['reviewers'])
    return result


def expand_aspects(aspects):
    if 'mixed' in aspects:
        return list(ASPECTS)
    if not aspects or any(aspect not in ASPECTS for aspect in aspects):
        raise ValueError('Choose explicit review aspects, or mixed')
    return [aspect for aspect in ASPECTS if aspect in aspects]


def balance_aspects(units, requested, answered):
    # During a repair, fill gaps in the whole session before repeating an aspect.
    counts = {a: sum(key[1] == a for key in answered) for a in requested}
    groups = {a: [u for u in reversed(units) if u['aspect'] == a] for a in requested}
    balanced = []
    while any(groups.values()):
        aspect = min((a for a in requested if groups[a]), key=counts.get)
        balanced.append(groups[aspect].pop())
        counts[aspect] += 1
    return balanced


def unit_key(unit):
    return (unit['property'], unit['aspect'], unit.get('target', ''))


def select_units(entries, mode='overview', count=5, topic='', seed=0, aspects=None, root=ROOT, exclude=()):
    if mode not in MODES or count < 1:
        raise ValueError('Choose a valid mode and a positive count')
    pool = list(entries.values())
    exact_deep = False
    aliases = {name.casefold(): entry for entry in pool
               for name in [entry['id'], *entry.get('aliases', []), entry.get('rule', {}).get('id', '')]
               if name}
    if mode == 'deep' and topic.casefold() in aliases:
        exact_deep = True
        pending = [aliases[topic.casefold()]]
        pool, seen = [], set()
        while pending:
            entry = pending.pop(0)
            if entry['id'] in seen:
                continue
            seen.add(entry['id'])
            pool.append(entry)
            dependencies = [*entry.get('depends_on', []), *entry.get('prerequisites', []),
                            *entry.get('rule', {}).get('depends_on', [])]
            pending.extend(aliases[name.casefold()] for name in dependencies if name.casefold() in aliases)
    elif topic:
        terms = topic.lower().split()
        def matches(entry):
            content = ' '.join(str(entry.get(k, '')) for k in
                               ('id', 'title', 'category', 'directory', 'origin', 'aliases', 'parent')).lower()
            if topic.lower() in ('networking', 'network', 'peers'):
                content += ' networking' if ('net-' in entry['id'].lower() or 'peer' in content) else ''
            return all(t in content for t in terms)
        pool = [e for e in pool if matches(e)]
    requested = expand_aspects(aspects or (['intent'] if mode in ('overview', 'scatter', 'gaps') else ASPECTS))
    excluded = set(exclude)
    units = [u for entry in pool for u in review_units(entry)
             if u['aspect'] in requested and unit_key(u) not in excluded]
    rng = random.Random(seed)
    if not exact_deep:
        rng.shuffle(units)
    if mode in ('gaps', 'stale', 'disagreements'):
        summary = review_summary(entries, root)
        def status(unit):
            rows = summary.get(unit['property'], {}).get('aspects', {}).get(unit['aspect'], {}).get('rows', [])
            return [r for r in rows if r.get('target', '') == unit['target']]
        if mode == 'gaps':
            units.sort(key=lambda u: len({r['reviewer'] for r in status(u)
                                         if r['freshness'] == 'current' and r['verdict'] not in ('skip', 'unsure')}))
        else:
            units = [u for u in units if any(r['freshness'] != 'current' if mode == 'stale'
                                            else r['verdict'] in ('disagree', 'question') for r in status(u))]
    elif mode == 'overview':
        # Prefer named outcomes, then rotate categories. Dependency depth alone does not measure abstraction.
        units.sort(key=lambda u: (u['property'] not in ('TL-A001', 'FC-S001', 'NET-S001'),
                                  len(entries[u['property']].get('parent', ''))))
        ordered, used = [], set()
        for unit in units:
            category = entries[unit['property']]['category']
            if category not in used:
                ordered.append(unit)
                used.add(category)
        units = ordered + [u for u in units if u not in ordered]
    if aspects and len(requested) > 1:
        units = balance_aspects(units, requested, excluded)
    return units[:count]


def question_for(unit, entries, root=ROOT):
    entry = entries[unit['property']]
    bank = root / 'formal/questions.toml'
    if bank.exists():
        for question in tomllib.loads(bank.read_text(encoding='utf-8')).get('question', []):
            if question['property'] == unit['property'] and question.get('aspect', 'intent') == unit['aspect']:
                result = {key: question[key] for key in ('id', 'prompt', 'options') if key in question}
                options = list(result.get('options', []))
                for label in ('Other — enter an answer', "I'm unsure", 'Skip'):
                    if label not in options:
                        options.append(label)
                result['options'] = options
                return result
    subjects = dict(intent='Does this requirement describe the behaviour you want?',
                    zip='Does this ZIP passage accurately describe the requirement?',
                    specification='Does this formal statement express the requirement under its assumptions?',
                    correspondence='Does the named implementation evidence support this claim?')
    return dict(id='', prompt=subjects[unit['aspect']], options=[
        'Agree', 'I have a question', 'Disagree', 'Other — enter an answer', "I'm unsure", 'Skip'])


def draft_dir(root):
    folder = Path.home() / '.cache/crosslink-review' / digest(str(root.resolve()))[:16]
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def draft_path(root, session_id):
    if not re.fullmatch(r'[0-9a-f]{12}', session_id):
        raise ValueError('Invalid session ID')
    return draft_dir(root) / (session_id + '.json')


def save_draft(root, session):
    path = draft_path(root, session['session'])
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(session, indent=2) + '\n', encoding='utf-8')
    temporary.replace(path)


def next_question(session, entries, root):
    answered = {(r['property'], r['aspect'], r.get('target', '')) for r in session['review']}
    unrecorded = len(session['review']) - session.get('published_count', 0)
    progress = dict(recorded=session.get('published_count', 0), unrecorded=unrecorded,
                    checkpoint_recommended=unrecorded >= 5,
                    requested_aspects=session.get('requested_aspects', []),
                    aspect_counts={aspect: sum(u['aspect'] == aspect for u in session['units']) for aspect in ASPECTS},
                    completed_aspect_counts={aspect: sum(r['aspect'] == aspect for r in session['review']) for aspect in ASPECTS})
    unit = next((u for u in session['units'] if (u['property'], u['aspect'], u['target']) not in answered), None)
    if unit is None:
        return dict(session=session['session'], complete=True, answered=len(answered), total=len(session['units']), **progress)
    if 'question' not in unit:
        raise ValueError('This draft predates pinned question snapshots. Start a new session.')
    try:
        entry = entries[unit['property']]
        current = fingerprint(entry, unit['aspect'], unit['target'], root)
        if current['digest'] != unit['fingerprint']:
            raise ValueError('The reviewed inputs changed.')
    except (KeyError, ValueError, FileNotFoundError) as exc:
        return dict(session=session['session'], complete=False, answered=len(answered),
                    total=len(session['units']), blocked=f'{exc} Preserve completed answers and replan.',
                    **progress)
    content = dict(requirement=entry['requirement'], assumptions=entry.get('assumptions', []))
    if unit['aspect'] == 'specification':
        content.update(spec=entry['human_review']['spec'], statement=unit['target'])
        content['code'] = verify.definition(safe_path(root, content['spec']).read_text(encoding='utf-8'), unit['target'])[2]
    if unit['aspect'] == 'zip':
        content['file'] = entry['artifacts']['Draft ZIP']
    if unit['aspect'] == 'correspondence':
        content['claim'] = next(c for g in entry['correspondence'].values() for c in g['claims']
                                if c['id'] == unit['target'])
        content['artifacts'] = entry['artifacts']
    return dict(session=session['session'], complete=False, answered=len(answered), total=len(session['units']),
                unit=unit, question=unit['question'], content=content, **progress)


def render_toml(session):
    def scalar(value):
        return json.dumps(value, ensure_ascii=False)
    output = []
    for key in ('version', 'reviewer', 'started', 'completed', 'revision', 'book_tree', 'mode',
                'origin', 'seed', 'topic', 'requested_aspects', 'session'):
        if key in session:
            output.append(f'{key} = {scalar(session[key])}')
    for row in session['review']:
        output.extend(['', '[[review]]'])
        for key in ('property', 'aspect', 'target', 'verdict', 'fingerprint', 'question_id',
                    'question_prompt', 'question_options', 'question_digest', 'answer', 'note', 'source'):
            if key in row:
                output.append(f'{key} = {scalar(row[key])}')
    return '\n'.join(output) + '\n'


def pending_files(root, session):
    # A crash may leave a completed file whose boundary never reached the draft.
    folder = root / 'reviews/human' / valid_reviewer(session['reviewer'])
    name = datetime.fromisoformat(session['started']).strftime('%Y%m%dT%H%M%SZ')
    prefix = f"{name}-{session['revision'][:12]}-{session['session']}-{session.get('published_count', 0):06d}-"
    return list(folder.glob(prefix + '*.toml'))


def publish_batch(root, session, entries):
    """Write only confirmed, unrecorded answers and recover safely after an interrupted save."""
    start = session.get('published_count', 0)
    end = len(session['review'])
    if not isinstance(start, int) or not 0 <= start <= end:
        raise ValueError('Invalid draft publication boundary')
    pending = session['review'][start:]
    if not pending:
        return None
    batch = dict(session, completed=datetime.now(timezone.utc).isoformat(), review=pending)
    validate_session(batch, entries)
    name = datetime.fromisoformat(session['started']).strftime('%Y%m%dT%H%M%SZ')
    folder = root / 'reviews/human' / valid_reviewer(session['reviewer'])
    folder.mkdir(parents=True, exist_ok=True)
    # The same pending answers always address the same file, including after a crash.
    filename = f"{name}-{session['revision'][:12]}-{session['session']}-{start:06d}-{end:06d}-{digest(pending)[:12]}.toml"
    path = folder / filename
    if any(other != path for other in pending_files(root, session)):
        raise ValueError('Overlapping checkpoint found. Preserve both files and inspect the draft.')
    if path.exists():
        previous = validate_session(tomllib.loads(path.read_text(encoding='utf-8')), entries)
        fields = ('version', 'reviewer', 'started', 'revision', 'book_tree', 'mode', 'origin', 'seed', 'session', 'review')
        if any(previous.get(key) != batch.get(key) for key in fields):
            raise ValueError('Existing checkpoint differs from the pending review batch')
    else:
        with path.open('x', encoding='utf-8', newline='\n') as out:
            out.write(render_toml(batch))
    relative = path.relative_to(root).as_posix()
    session.setdefault('checkpoint_files', []).append(relative)
    session['published_count'] = end
    return relative


def input_paths(root, units, entries):
    refs = ['formal/properties.toml', 'formal/questions.toml']
    for unit in units:
        fp = fingerprint(entries[unit['property']], unit['aspect'], unit['target'], root)
        refs.extend(path.partition('#')[0] for path in fp['files'])
    return sorted(set(refs))


def require_committed_inputs(root, units, entries):
    if git(root, 'branch', '--show-current') != 'dev':
        raise ValueError('Run human reviews from dev')
    if git(root, 'status', '--porcelain', '--', *input_paths(root, units, entries)):
        raise ValueError('Commit or resolve changes to selected review inputs before starting a review')


def require_pinned_inputs(root, units, entries, revision):
    if not re.fullmatch(r'[0-9a-f]{40}|[0-9a-f]{64}', revision):
        raise ValueError('Invalid pinned source revision')
    require_committed_inputs(root, units, entries)
    try:
        changed = git(root, 'diff', '--name-only', revision, '--', *input_paths(root, units, entries))
    except subprocess.CalledProcessError as exc:
        raise ValueError('Pinned revision is unavailable. Preserve this draft and start a new session.') from exc
    if changed:
        raise ValueError('Selected inputs changed from the pinned revision. Preserve this draft and start a new session linked to it.')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    for name in ('start', 'select'):
        p = commands.add_parser(name)
        if name == 'start':
            p.add_argument('--reviewer', required=True)
        p.add_argument('--mode', choices=MODES, default='overview')
        p.add_argument('--count', type=int, default=5)
        p.add_argument('--topic', default='')
        p.add_argument('--seed', type=int, help='Reproduce a selection using an explicit seed')
        p.add_argument('--aspect', choices=(*ASPECTS, 'mixed'), action='append', required=name == 'start')
    for name in ('next', 'resume', 'present', 'answer', 'checkpoint', 'finalize'):
        p = commands.add_parser(name)
        p.add_argument('session', nargs='?' if name == 'resume' else None)
        if name == 'present':
            p.add_argument('--prompt', required=True)
            p.add_argument('--option', action='append', required=True)
        if name == 'answer':
            p.add_argument('--verdict', choices=VERDICTS, required=True)
            p.add_argument('--note', default='')
            p.add_argument('--answer', default='')
            p.add_argument('--question-id', default='')
        if name in ('checkpoint', 'finalize'):
            p.add_argument('--confirm', action='store_true', help='Use only after the human confirms the review summary')
    p = commands.add_parser('replan')
    p.add_argument('session')
    p.add_argument('--aspect', choices=(*ASPECTS, 'mixed'), action='append', required=True)
    p.add_argument('--count', type=int, required=True, help='Number of remaining unanswered review units')
    p.add_argument('--topic', default=None)
    p.add_argument('--confirm', action='store_true')
    commands.add_parser('check')
    commands.add_parser('export')
    args = parser.parse_args(argv)
    root = ROOT
    entries = load_catalogue(root)
    if args.command in ('check', 'export'):
        data = load_reviews(root)
        return dict(sessions=len(data), properties=review_summary(entries, root)) if args.command == 'export' else dict(sessions=len(data), valid=True)
    if args.command in ('start', 'select'):
        if args.seed is None:
            args.seed = random.SystemRandom().randrange(2 ** 63)
        units = select_units(entries, args.mode, args.count, args.topic, args.seed, args.aspect, root)
        if args.command == 'select':
            return units
        if not units:
            raise ValueError('No review units match this selection')
        revision = git(root, 'rev-parse', 'HEAD')
        require_committed_inputs(root, units, entries)
        session = dict(version=1, reviewer=valid_reviewer(args.reviewer),
                       started=datetime.now(timezone.utc).isoformat(), revision=revision,
                       book_tree=git(root, 'rev-parse', 'HEAD:crosslink_book'), mode=args.mode,
                       origin='interactive', seed=args.seed, topic=args.topic, requested_aspects=expand_aspects(args.aspect), session=uuid.uuid4().hex[:12],
                       units=units, review=[])
        for unit in units:
            unit['fingerprint'] = fingerprint(entries[unit['property']], unit['aspect'], unit['target'], root)['digest']
            unit['question'] = question_for(unit, entries, root)
        save_draft(root, session)
        return next_question(session, entries, root)
    if args.command == 'resume' and args.session is None:
        return [dict(session=p.stem, **{k: v for k, v in json.loads(p.read_text(encoding='utf-8')).items()
                                       if k in ('reviewer', 'started', 'mode', 'published', 'published_count', 'checkpoint_files')})
                for p in sorted(draft_dir(root).glob('*.json'))]
    session = json.loads(draft_path(root, args.session).read_text(encoding='utf-8'))
    if session.get('published') and args.command in ('present', 'answer', 'checkpoint', 'finalize', 'replan'):
        raise ValueError('This session was finalized. Start a new session for another judgement.')
    if args.command in ('answer', 'present', 'replan') and pending_files(root, session):
        raise ValueError('Interrupted checkpoint. Retry the confirmed checkpoint before continuing.')
    if args.command == 'replan':
        answered = {unit_key(row) for row in session['review']}
        topic = session.get('topic', '') if args.topic is None else args.topic
        requested = expand_aspects(args.aspect)
        units = select_units(entries, session['mode'], args.count, topic, session.get('seed', 0), requested, root,
                             exclude=answered)
        if not units:
            raise ValueError('No unanswered units match the requested aspects and topic. The draft is unchanged.')
        require_pinned_inputs(root, units, entries, session['revision'])
        for unit in units:
            unit['fingerprint'] = fingerprint(entries[unit['property']], unit['aspect'], unit['target'], root)['digest']
            unit['question'] = question_for(unit, entries, root)
        if not args.confirm:
            return dict(confirmation_required=True, remaining=units, revision=session['revision'],
                        requested_aspects=requested,
                        remaining_aspect_counts={a: sum(u['aspect'] == a for u in units) for a in ASPECTS})
        preserved = [unit for unit in session['units'] if unit_key(unit) in answered]
        if len(preserved) != len(answered):
            raise ValueError('Draft answers do not match the existing selection. The draft is unchanged.')
        session['units'] = preserved + units
        session['topic'] = topic
        session['requested_aspects'] = requested
        save_draft(root, session)
    elif args.command in ('present', 'answer'):
        current = next_question(session, entries, root)
        if 'blocked' in current:
            raise ValueError(current['blocked'])
        if current['complete']:
            raise ValueError('Session is complete')
        unit = current['unit']
        question = unit['question']
        if args.command == 'present':
            if question.get('id'):
                raise ValueError('This question is already pinned. Use next to read it.')
            choices = [s.strip() for s in args.option]
            extras = ['Other — enter an answer', "I'm unsure", 'Skip']
            if (not args.prompt.strip() or len(choices) < 2 or not all(choices)
                    or len(set(choices)) != len(choices) or set(choices).intersection(extras)):
                raise ValueError('Provide a prompt and distinct substantive choices only.')
            question.update(id='scenario-' + digest([args.prompt, choices])[:16],
                            prompt=args.prompt, options=choices + extras)
            save_draft(root, session)
            return current
        if not question.get('id') and re.fullmatch(r'[A-Za-z][.)]?', args.answer.strip()):
            raise ValueError('A letter alone is ambiguous for a generic prompt. Record the answer text.')
        question_id = question.get('id', '')
        if args.question_id and args.question_id != question_id:
            raise ValueError('Question ID differs from the question pinned at session start')
        row = {key: unit[key] for key in ('property', 'aspect', 'target', 'fingerprint')}
        row.update(question_prompt=question['prompt'], question_options=question['options'],
                   question_digest=digest(dict(id=question_id, prompt=question['prompt'], options=question['options'])))
        row.update(verdict=args.verdict, answer=args.answer, note=args.note,
                   question_id=question_id)
        session['review'].append(row)
        validate_session(dict(session, completed=datetime.now(timezone.utc).isoformat()), entries)
        save_draft(root, session)
    elif args.command in ('checkpoint', 'finalize'):
        first = session.get('published_count', 0)
        if not isinstance(first, int) or not 0 <= first <= len(session['review']):
            raise ValueError('Invalid draft publication boundary')
        pending = session['review'][first:]
        if not args.confirm:
            return dict(confirmation_required=True, summary=pending, revision=session['revision'],
                        recorded=first, answered=len(session['review']))
        if not session['review'] and args.command == 'finalize':
            raise ValueError('Cannot finalize an empty review')
        path = publish_batch(root, session, entries)
        if args.command == 'finalize':
            session['completed'] = datetime.now(timezone.utc).isoformat()
            session['published'] = path or session['checkpoint_files'][-1]
        save_draft(root, session)
        return dict(file=path, review=pending, revision=session['revision'],
                    recorded=session.get('published_count', 0), answered=len(session['review']),
                    finalized=args.command == 'finalize', files=session.get('checkpoint_files', []))
    return next_question(session, entries, root)


if __name__ == '__main__':
    sys.stdout.reconfigure(encoding='utf-8')
    try:
        print(json.dumps(main(), indent=2, ensure_ascii=False))
    except (ValueError, OSError, KeyError, tomllib.TOMLDecodeError) as exc:
        sys.exit(str(exc))
