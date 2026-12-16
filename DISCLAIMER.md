# Disclaimer / Отказ от ответственности

> This is a plain-language disclaimer, not legal advice. If you need a
> legally binding opinion for your jurisdiction, consult a qualified lawyer.
> The English text is the reference version; the Russian text is a courtesy
> translation. / Это отказ от ответственности простым языком, а не
> юридическая консультация. Для юридически обязывающего мнения по вашей
> юрисдикции обратитесь к квалифицированному юристу. Основной является
> английская редакция; русский текст дан для удобства.

## English

### AI-generated software under human control

skill-graph-repair (the Rust crawler and dispatcher, shared crates,
documentation, and associated artifacts) was produced by artificial
intelligence systems under human direction, review, and control. Humans chose
the goals, constrained the work, and reviewed the result, but no human or AI
has guaranteed that the software is correct, complete, secure, or suitable
for any particular purpose. Treat AI-generated code as you would treat code
from an unfamiliar contributor: review it, test it, and verify it before
relying on it.

### No warranty

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE, TITLE, NON-INFRINGEMENT, ACCURACY, SECURITY,
AND FREEDOM FROM ERRORS OR HARMFUL COMPONENTS. The authors do not warrant that
the software will be uninterrupted, error-free, or safe for any particular
system or data.

### Assumption of risk

This software walks skill directories under a configured home, reads
`SKILL.md` files, writes a JSON accumulator and SQLite databases, and can
create kanban tasks. You are solely responsible for the directory it scans,
the state it writes, the tasks it creates, and any repair batch you let it
schedule. Classification is best-effort: a broken edge may be missed and a
live edge may be misclassified. An idle-window forecast is a prediction, not
a guarantee. Keep backups of anything the software can read or change, and
start with a disposable home directory.

### Limitation of liability

TO THE MAXIMUM EXTENT PERMITTED BY APPLICABLE LAW, THE AUTHORS, COPYRIGHT
HOLDERS, CONTRIBUTORS, AND THE AI SYSTEMS OR PROVIDERS THAT GENERATED OR
ASSISTED WITH THIS SOFTWARE SHALL NOT BE LIABLE FOR ANY DIRECT, INDIRECT,
INCIDENTAL, SPECIAL, EXEMPLARY, CONSEQUENTIAL, OR PUNITIVE DAMAGES, INCLUDING
BUT NOT LIMITED TO LOSS OF DATA, LOSS OF SKILL GRAPH INTEGRITY, LOSS OF
PROFITS, BUSINESS INTERRUPTION, SYSTEM FAILURE, OR ANY OTHER DAMAGES ARISING
OUT OF OR IN CONNECTION WITH THE USE OR INABILITY TO USE THE SOFTWARE, EVEN IF
ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

Some jurisdictions do not allow the exclusion of certain warranties or the
limitation of certain damages. In such a jurisdiction, the exclusions and
limitations above apply to the fullest extent permitted, and the authors'
aggregate liability is limited to the minimum amount required by law. Nothing
in this disclaimer waives liability that cannot lawfully be waived.

### Indemnity

You agree to indemnify and hold harmless the authors, copyright holders, and
contributors from any claim, damage, loss, or expense (including reasonable
legal fees) arising from your use, modification, or distribution of the
software or your violation of applicable law.

### No professional advice

Nothing in this repository is legal, security, medical, financial, or other
professional advice. The documentation describes what the software is
intended to do, not what is safe or lawful to do on your system.

### Your responsibilities

- Read the code and the documentation before running it.
- Point `SKILL_GRAPH_HOME` / `HERMES_HOME` at a directory you are authorized
  to scan, with backups of the state files.
- Review the kanban tasks the dispatcher creates before running a repair
  batch.
- Respect the laws and policies that apply to you.
- Do not use the software to access or modify data you are not authorized to
  handle.

### Attribution

Attribution is appreciated and not required: the software is released under
the MIT license. If you reuse this work, please credit "DScoNOIZ" and link to
the original repository.

## Русский

### Программное обеспечение, созданное ИИ под контролем человека

skill-graph-repair (Rust-crawler и dispatcher, общие крейты, документация и
связанные материалы) создан системами искусственного интеллекта под
руководством, проверкой и контролем человека. Люди ставили цели,
ограничивали работу и проверяли результат, но ни человек, ни ИИ не
гарантирует, что программное обеспечение корректно, полно, безопасно или
пригодно для какой-либо конкретной цели. Относитесь к коду, созданному ИИ,
так же, как к коду незнакомого разработчика: проверяйте, тестируйте и
убеждайтесь в нём до использования.

### Отсутствие гарантий

ПРОГРАММНОЕ ОБЕСПЕЧЕНИЕ ПРЕДОСТАВЛЯЕТСЯ «КАК ЕСТЬ» (AS IS), БЕЗ КАКИХ-ЛИБО
ГАРАНТИЙ, ЯВНЫХ ИЛИ ПОДРАЗУМЕВАЕМЫХ, ВКЛЮЧАЯ, ПОМИМО ПРОЧЕГО, ГАРАНТИИ
ТОВАРНОЙ ПРИГОДНОСТИ, ПРИГОДНОСТИ ДЛЯ КОНКРЕТНОЙ ЦЕЛИ, ПРАВА СОБСТВЕННОСТИ,
НЕНАРУШЕНИЯ ПРАВ ТРЕТЬИХ ЛИЦ, ТОЧНОСТИ, БЕЗОПАСНОСТИ И ОТСУТСТВИЯ ОШИБОК ИЛИ
ВРЕДОНОСНЫХ КОМПОНЕНТОВ. Авторы не гарантируют бесперебойную, безошибочную
или безопасную работу для какой-либо конкретной системы или данных.

### Принятие риска

Программа обходит каталоги навыков под настроенным домашним каталогом,
читает файлы `SKILL.md`, пишет JSON-аккумулятор и базы SQLite и может
создавать задачи kanban. Вы несёте единоличную ответственность за каталог,
который она сканирует, за записываемое состояние, за создаваемые задачи и за
любой ремонтный батч, который ей позволено запланировать. Классификация
носит best-effort характер: сломанная связь может быть пропущена, а живая —
ошибочно классифицирована. Прогноз окна простоя — это предсказание, а не
гарантия. Держите резервные копии всего, что программа может прочитать или
изменить, и начинайте с одноразового домашнего каталога.

### Ограничение ответственности

В МАКСИМАЛЬНОЙ СТЕПЕНИ, ДОПУСТИМОЙ ПРИМЕНИМЫМ ПРАВОМ, АВТОРЫ, ПРАВООБЛАДАТЕЛИ,
УЧАСТНИКИ, А ТАКЖЕ СИСТЕМЫ ИИ И ИХ ПОСТАВЩИКИ, КОТОРЫЕ СОЗДАЛИ ЭТО
ПРОГРАММНОЕ ОБЕСПЕЧЕНИЕ ИЛИ СОДЕЙСТВОВАЛИ ЕГО СОЗДАНИЮ, НЕ НЕСУТ
ОТВЕТСТВЕННОСТИ ЗА ЛЮБЫЕ ПРЯМЫЕ, КОСВЕННЫЕ, СЛУЧАЙНЫЕ, ОСОБЫЕ, ШТРАФНЫЕ,
ПОСЛЕДУЮЩИЕ ИЛИ ИНЫЕ УБЫТКИ, ВКЛЮЧАЯ, ПОМИМО ПРОЧЕГО, ПОТЕРЮ ДАННЫХ,
ПОТЕРЮ ЦЕЛОСТНОСТИ ГРАФА НАВЫКОВ, УПУЩЕННУЮ ВЫГОДУ, ПРОСТОЙ, ОТКАЗ СИСТЕМЫ
ИЛИ ИНЫЕ УБЫТКИ, ВОЗНИКШИЕ В СВЯЗИ С ИСПОЛЬЗОВАНИЕМ ИЛИ НЕВОЗМОЖНОСТЬЮ
ИСПОЛЬЗОВАНИЯ ПРОГРАММНОГО ОБЕСПЕЧЕНИЯ, ДАЖЕ ЕСЛИ О ВОЗМОЖНОСТИ ТАКИХ
УБЫТКОВ БЫЛО ИЗВЕСТНО.

В некоторых юрисдикциях не допускается исключение отдельных гарантий или
ограничение отдельных видов убытков. В такой юрисдикции приведённые выше
исключения и ограничения применяются в максимально допустимой степени, а
совокупная ответственность авторов ограничивается минимальной суммой,
требуемой законом. Ничто в настоящем отказе не отменяет ответственность,
которая не может быть отменена по закону.

### Возмещение вреда (indemnity)

Вы соглашаетесь возместить авторам, правообладателям и участникам вред и
оградить их от любых претензий, убытков, потерь и расходов (включая разумные
юридические издержки), возникших в связи с использованием, изменением или
распространением вами программного обеспечения либо нарушением применимого
законодательства.

### Отсутствие профессиональных консультаций

Ничто в этом репозитории не является юридической, охранной, медицинской,
финансовой или иной профессиональной консультацией. Документация описывает,
что программа должна делать, а не то, что безопасно или законно делать на
вашей системе.

### Ваши обязанности

- Прочитайте код и документацию до запуска.
- Укажите `SKILL_GRAPH_HOME` / `HERMES_HOME` на каталог, который вам
  разрешено сканировать, и имейте резервные копии файлов состояния.
- Проверяйте задачи kanban, которые создаёт dispatcher, до запуска
  ремонтного батча.
- Соблюдайте законы и правила, которые к вам применяются.
- Не используйте программу для доступа к данным или их изменения, если вы
  не уполномочены с ними работать.

### Авторство

Указание авторства приветствуется и не требуется: программное обеспечение
выпущено под лицензией MIT. Если вы повторно используете работу, укажите
«DScoNOIZ» и ссылку на исходный репозиторий.
