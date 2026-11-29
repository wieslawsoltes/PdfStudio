//! Generate a deterministic interoperability fixture for Poppler, MuPDF and PDF.js.
//! cargo run -p pdf-studio-pdf --example appearance_validation -- /tmp/native-editor.pdf
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, Stream,
};
use pdf_studio_pdf::*;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/pdfstudio-native-editor.pdf".into());
    let mut document = Document::with_version("1.7");
    let root = document.new_object_id();
    let font=document.add_object(dictionary!{"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let content = document.add_object(Stream::new(
        Dictionary::new(),
        Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 11.into()]),
                Operation::new("Td", vec![40.into(), 699.into()]),
                Operation::new(
                    "Tj",
                    vec![Object::string_literal(
                        "This line remains an original vector text stream.",
                    )],
                ),
                Operation::new("ET", vec![]),
            ],
        }
        .encode()?,
    ));
    let page=document.add_object(dictionary!{"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),612.into(),792.into()],"Contents"=>content,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}});
    document.objects.insert(
        root,
        dictionary! {"Type"=>"Pages","Kids"=>vec![Object::Reference(page)],"Count"=>1}.into(),
    );
    let catalog = document.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    document.trailer.set("Root", catalog);
    let mut input = vec![];
    document.save_to(&mut input)?;
    if let Some(original_target) = std::env::args().nth(2) {
        std::fs::write(original_target, &input)?;
    }
    let mut editor = PdfEditor::open(&input, OpenOptions::default())?;
    editor.set_default_font(include_bytes!(
        "../../pdf-studio-document/assets/DejaVuSans.ttf"
    ))?;
    let text = |at, text: &str, size| Command::AddText {
        page: 0,
        at,
        text: text.into(),
        size,
        color: [0.08, 0.14, 0.24],
    };
    editor.apply(&[
        text([40.,748.],"Native PDF editing",25.),
        text([40.,720.],"Reusable object-graph editor · visual interoperability fixture",11.),
        text([40.,659.],"Editable Unicode field",12.),
        Command::AddField{page:0,field:NewField{name:"Customer".into(),rect:[40.,610.,365.,645.],kind:NewFieldKind::Text{multiline:false,value:"Łukasz · Καλημέρα · Привет".into()},required:true,read_only:false,font_size:14.}},
        Command::AddField{page:0,field:NewField{name:"Approved".into(),rect:[40.,570.,60.,590.],kind:NewFieldKind::Checkbox{checked:true},required:false,read_only:false,font_size:12.}},
        text([76.,575.],"Approved checkbox remains interactive",12.),
        text([40.,550.],"Choice widget",12.),
        Command::AddField{page:0,field:NewField{name:"Status".into(),rect:[40.,505.,365.,538.],kind:NewFieldKind::Choice{options:vec![ChoiceOption{export:"review".into(),display:"In review".into()},ChoiceOption{export:"approved".into(),display:"Approved".into()}],selected:vec!["approved".into()],multi_select:false,combo:true},required:false,read_only:false,font_size:13.}},
        text([40.,482.],"Multiline field",12.),
        Command::AddField{page:0,field:NewField{name:"Notes".into(),rect:[40.,380.,365.,470.],kind:NewFieldKind::Text{multiline:true,value:"Multiple lines remain editable.\nUnicode: Łódź / Αθήνα.\nText values and visible appearances agree.".into()},required:false,read_only:false,font_size:13.}},
        text([40.,317.],"Highlight over live vector text",15.),
        Command::AddAnnotation{page:0,annotation:Annotation{kind:AnnotationKind::Highlight,rect:[38.,309.,320.,334.],color:[1.,0.81,0.05],opacity:0.35,..Default::default()}},
        text([40.,269.],"Ink and geometric annotations",12.),
        Command::AddAnnotation{page:0,annotation:Annotation{kind:AnnotationKind::Ink,rect:[35.,112.,366.,242.],ink:vec![vec![[45.,145.],[90.,202.],[135.,145.],[180.,205.],[225.,150.],[275.,210.],[340.,150.]]],color:[0.12,0.35,0.8],width:3.,..Default::default()}},
        Command::AddAnnotation{page:0,annotation:Annotation{kind:AnnotationKind::Rectangle,rect:[410.,120.,560.,240.],color:[0.07,0.5,0.35],fill:Some([0.88,0.97,0.93]),width:2.,..Default::default()}},
        Command::AddAnnotation{page:0,annotation:Annotation{kind:AnnotationKind::FreeText,rect:[405.,592.,570.,675.],contents:"Native FreeText\nUnicode: Łódź".into(),color:[0.1,0.3,0.65],fill:Some([0.92,0.96,1.]),font_size:13.,..Default::default()}},
        text([410.,531.],"Original JPEG bytes",11.),
        text([40.,65.],"AP streams, AcroForm values, original text and resources are retained.",10.),
    ])?;
    editor.add_jpeg(
        0,
        [425., 390., 555., 520.],
        include_bytes!("../tests/fixtures/quadrants.jpg"),
    )?;
    std::fs::write(&target, editor.save()?)?;
    println!("{target}");
    Ok(())
}
