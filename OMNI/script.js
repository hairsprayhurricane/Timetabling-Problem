
const $=s=>document.querySelector(s), $$=s=>document.querySelectorAll(s);
let selectedFile=null;
function toast(message){const t=$('#toast');t.textContent=message;t.classList.add('show');clearTimeout(window.toastTimer);window.toastTimer=setTimeout(()=>t.classList.remove('show'),3300)}
function showPage(id){$$('.page-view').forEach(p=>p.classList.toggle('active',p.id===id));$$('.nav button[data-page]').forEach(b=>b.classList.toggle('active',b.dataset.page===id));const active=$(`.nav button[data-page="${id}"]`);if($('#crumbName'))$('#crumbName').textContent=active?active.textContent.trim(): 'Главная';document.querySelector('.sidebar')?.classList.remove('mobile-expanded');window.scrollTo({top:0,behavior:'smooth'})}
$$('.nav button[data-page]').forEach(b=>b.addEventListener('click',()=>showPage(b.dataset.page)));
$$('[data-goto]').forEach(b=>b.addEventListener('click',()=>showPage(b.dataset.goto)));

$('#browseBtn').addEventListener('click',()=>$('#fileInput').click());
$('#fileInput').addEventListener('change',e=>setFile(e.target.files[0]));
function setFile(file){if(!file)return;const ext=file.name.split('.').pop().toLowerCase();if(!['xlsx','xls','csv','ods'].includes(ext)){toast('Поддерживаются только файлы XLSX, XLS, CSV и ODS.');return}if(file.size>20*1024*1024){toast('Размер файла превышает 20 МБ.');return}selectedFile=file;$('#fileName').textContent=file.name;$('#fileSize').textContent=(file.size/1024/1024).toFixed(2)+' МБ';$('#fileInfo').classList.add('show');$('#sendBtn').disabled=false}
$('#removeFile').addEventListener('click',()=>{selectedFile=null;$('#fileInput').value='';$('#fileInfo').classList.remove('show');$('#sendBtn').disabled=true});
$('#sendBtn').addEventListener('click',()=>{if(!selectedFile)return;toast('Файл выбран для обработки.');});
const dz=$('#dropzone');['dragenter','dragover'].forEach(ev=>dz.addEventListener(ev,e=>{e.preventDefault();dz.classList.add('drag')}));['dragleave','drop'].forEach(ev=>dz.addEventListener(ev,e=>{e.preventDefault();dz.classList.remove('drag')}));dz.addEventListener('drop',e=>setFile(e.dataTransfer.files[0]));
if($('#tableSearch')&&$('#fileRows'))$('#tableSearch').addEventListener('input',e=>{const q=e.target.value.toLowerCase();$('#fileRows').querySelectorAll('tr').forEach(r=>r.style.display=r.textContent.toLowerCase().includes(q)?'':'none')});
if($('#helpBtn'))$('#helpBtn').addEventListener('click',()=>toast('Контакты поддержки можно будет добавить в настройках проекта.'));


// OMNI sidebar: hover + pin toggle

const sideMenu = document.querySelector('.sidebar');
const sidebarToggle = document.querySelector('#sidebarToggle');

if (sideMenu && sidebarToggle) {
  sideMenu.addEventListener('mouseenter', () => document.body.classList.add('sidebar-open'));
  sideMenu.addEventListener('mouseleave', () => {
    if (!sideMenu.classList.contains('pinned') && !sideMenu.classList.contains('mobile-expanded')) {
      document.body.classList.remove('sidebar-open');
    }
  });
  sidebarToggle.addEventListener('click', event => {
    event.stopPropagation();

    const pinned = sideMenu.classList.toggle('pinned');
    document.body.classList.toggle('sidebar-open', pinned);

    sidebarToggle.setAttribute('aria-pressed', String(pinned));
    sidebarToggle.setAttribute(
      'aria-label',
      pinned ? 'Открепить меню' : 'Закрепить меню'
    );
  });

  if (window.matchMedia('(hover: none)').matches) {
    sideMenu.addEventListener('click', event => {
      if (event.target.closest('.sidebar-toggle')) return;

      if (!sideMenu.classList.contains('mobile-expanded')) {
        sideMenu.classList.add('mobile-expanded');
        document.body.classList.add('sidebar-open');
      }
    });

    document.addEventListener('click', event => {
      if (!sideMenu.contains(event.target) &&
          !sideMenu.classList.contains('pinned')) {
        sideMenu.classList.remove('mobile-expanded');
        document.body.classList.remove('sidebar-open');
      }
    });
  }
}
